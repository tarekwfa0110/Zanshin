//! Discovery of app and website candidates for the activity editor.
//!
//! Everything here is local and read-only. Browser bookmarks are only read
//! when the user explicitly opts in, and only domains/titles are returned.

use crate::activity::{canonicalize_allowed_websites, normalize_website_domain};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SOURCE_RUNNING: &str = "running";
const SOURCE_INSTALLED: &str = "installed";
const SOURCE_SHORTCUT: &str = "shortcut";
const SOURCE_TAB: &str = "tab";
const SOURCE_ACTIVITY: &str = "activity";
const SOURCE_BOOKMARK: &str = "bookmark";

const NAME_RANK_STEM: u8 = 5;
const NAME_RANK_RUNNING_DESCRIPTION: u8 = 12;
const NAME_RANK_APP_PATHS_DESCRIPTION: u8 = 15;
const NAME_RANK_SHORTCUT: u8 = 20;
const NAME_RANK_UNINSTALL: u8 = 30;

/// Developer runtimes, SDKs, Windows system utilities, and installer helpers
/// are hidden from the picker. Users can still type an executable manually.
const EXCLUDED_DEVELOPER_EXE_STEMS: &[&str] = &[
    // Visual Studio, MSBuild, Windows SDK, debuggers.
    "devenv",
    "vsixinstaller",
    "vswhere",
    "msbuild",
    "vctip",
    "perfwatson2",
    "winsdksetup",
    "windbg",
    "windbgx",
    "cdb",
    "ntsd",
    "signtool",
    "gflags",
    "umdh",
    "appverif",
    "nvfvsdksvc_x64",
    // Runtimes, shells, and developer tools.
    "bun",
    "deno",
    "node",
    "nvim",
    "vim",
    "ollama",
    "ollama app",
    "git",
    "git-bash",
    "git-cmd",
    "git-gui",
    "gitk",
    "cargo",
    "rustc",
    "rustup",
    "go",
    "java",
    "javac",
    "mvn",
    "gradle",
    "dotnet",
    "php",
    "ruby",
    "perl",
    "composer",
    "yarn",
    "pnpm",
    "npm",
    "npx",
    "tsc",
    "vite",
    "docker",
    "powershell_ise",
    "cmd",
];
const EXCLUDED_SYSTEM_EXE_STEMS: &[&str] = &[
    "iediag",
    "iediagcmd",
    "iexplore",
    "unins000",
    "updater",
    "ms-teamsupdate",
    "systemsettings",
    "mspaint",
    "notepad",
    "snippingtool",
    "wt",
    "winget",
    "wsl",
    "wslg",
    "shellmcpservers.packaging",
    "windowspackagemanagerserver",
    "store",
    "gethelp",
    "wab",
    "wabmig",
    "mplayer2",
    "wmplayer",
    "tabtip",
    "xboxpcappadminserver",
    "xboxpcappce",
];
const EXCLUDED_PATH_MARKERS: &[&str] = &[
    r"\microsoft visual studio\",
    r"\windows kits\",
    r"\windows sdk\",
    r"\frameviewsdk\",
    r"\programdata\package cache\",
    r"\windows\system32\",
    r"\windows\syswow64\",
    r"\windows\systemapps\",
    r"\windows\immersivecontrolpanel\",
    r"\windows\installer\",
    r"\windows\servicing\",
    r"\windows\winsxs\",
    r"\windows\regedit.exe",
    r"\common files\microsoft shared\ink\",
    r"\program files\windows mail\",
    r"\program files (x86)\windows media player\",
    r"\program files\git\",
    r"\program files\nodejs\",
    r"\program files\neovim\",
    r"\program files\wsl\",
];
const EXCLUDED_DISPLAY_NAME_PREFIXES: &[&str] = &[
    "uninstall ",
    "windows software development kit",
    "microsoft visual c++",
    "diagnostics utility for internet explorer",
];

const OPEN_TABS_MAX_AGE_SECS: u64 = 120;
const OPEN_TABS_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TAB_URL_BYTES: usize = 4096;
const MAX_TAB_TITLE_CHARS: usize = 300;
const MAX_TAB_ICON_BYTES: usize = 16_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppCandidate {
    pub exe: String,
    pub name: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebsiteCandidate {
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenTab {
    pub url: String,
    pub title: Option<String>,
    pub icon: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct StoredOpenTabsFile {
    #[serde(default)]
    reported_at: u64,
    #[serde(default)]
    tabs: Vec<StoredOpenTab>,
}

#[derive(Debug, Clone, Deserialize)]
struct StoredOpenTab {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    active: bool,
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
        SOURCE_TAB => 0,
        SOURCE_ACTIVITY => 1,
        SOURCE_BOOKMARK => 2,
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

fn clean_app_display_name(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_exe = if trimmed.to_ascii_lowercase().ends_with(".exe") {
        trimmed[..trimmed.len() - 4].trim_end()
    } else {
        trimmed
    };
    (!without_exe.is_empty()).then(|| without_exe.to_string())
}

fn is_dotted_numeric_suffix(rest: &str) -> bool {
    !rest.is_empty()
        && rest
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
        && rest.chars().any(|character| character.is_ascii_digit())
}

fn is_python_tool_stem(stem: &str) -> bool {
    if matches!(
        stem,
        "python" | "pythonw" | "py" | "pyw" | "pip" | "pip3" | "idle" | "idle3"
    ) {
        return true;
    }
    ["pythonw", "python", "pip", "pyw", "py", "idle3", "idle"]
        .iter()
        .any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(is_dotted_numeric_suffix)
        })
}

fn is_python_install_path(path_lower: &str) -> bool {
    path_lower.split('\\').any(|component| {
        component == "python"
            || component.starts_with("pythonsoftwarefoundation.")
            || component
                .strip_prefix("python")
                .is_some_and(|rest| rest.starts_with(|character: char| character.is_ascii_digit()))
    })
}

fn is_excluded_developer_tool(exe: &str, path: Option<&str>, name: Option<&str>) -> bool {
    let lower = exe.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    if EXCLUDED_DEVELOPER_EXE_STEMS.contains(&stem)
        || EXCLUDED_SYSTEM_EXE_STEMS.contains(&stem)
        || is_python_tool_stem(stem)
        || stem.starts_with("vcredist")
        || stem.starts_with("vc_redist")
        || stem.starts_with("uninstall")
    {
        return true;
    }
    if let Some(name) = name {
        let lower_name = name.trim().to_ascii_lowercase();
        if EXCLUDED_DISPLAY_NAME_PREFIXES
            .iter()
            .any(|prefix| lower_name.starts_with(prefix))
        {
            return true;
        }
    }
    let Some(path) = path else {
        return false;
    };
    let normalized = path.replace('/', "\\").to_ascii_lowercase();
    EXCLUDED_PATH_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
        || is_python_install_path(&normalized)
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
        if is_excluded_developer_tool(&seed.exe, seed.path.as_deref(), seed.name.as_deref()) {
            continue;
        }
        let Some(exe) = canonical_exe(&seed.exe) else {
            continue;
        };
        let fallback_name = default_app_name(&exe);
        let explicit_name = seed.name.as_deref().and_then(clean_app_display_name);
        let has_explicit_name = explicit_name.is_some();
        let candidate_name = explicit_name.unwrap_or_else(|| fallback_name.clone());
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
            icon: None,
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
    // Win32 shell APIs can reject forward slashes in registry paths.
    Some(path.replace('/', "\\"))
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

struct WebsiteEntry {
    source_rank: u8,
    source: &'static str,
    title: Option<String>,
    title_rank: u8,
    icon: Option<String>,
    icon_rank: u8,
    active: bool,
}

#[derive(Default)]
struct WebsiteMerge {
    title: Option<String>,
    title_rank: u8,
    icon: Option<String>,
    icon_rank: u8,
    active: bool,
}

fn merge_website_entry(
    merged: &mut HashMap<String, WebsiteEntry>,
    domain: String,
    source: &'static str,
    incoming: WebsiteMerge,
) {
    let rank = source_rank(source);
    let title = incoming
        .title
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let icon = incoming
        .icon
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    match merged.get_mut(&domain) {
        Some(existing) => {
            if rank < existing.source_rank {
                existing.source_rank = rank;
                existing.source = source;
            }
            if let Some(title) = title {
                if incoming.title_rank > existing.title_rank {
                    existing.title = Some(title);
                    existing.title_rank = incoming.title_rank;
                }
            }
            if let Some(icon) = icon {
                if incoming.icon_rank > existing.icon_rank {
                    existing.icon = Some(icon);
                    existing.icon_rank = incoming.icon_rank;
                }
            }
            existing.active |= incoming.active;
        }
        None => {
            let title_rank = if title.is_some() {
                incoming.title_rank
            } else {
                0
            };
            let icon_rank = if icon.is_some() {
                incoming.icon_rank
            } else {
                0
            };
            merged.insert(
                domain,
                WebsiteEntry {
                    source_rank: rank,
                    source,
                    title,
                    title_rank,
                    icon,
                    icon_rank,
                    active: incoming.active,
                },
            );
        }
    }
}

fn sanitize_tab_icon(icon: Option<String>) -> Option<String> {
    let icon = icon?.trim().to_string();
    if icon.len() > MAX_TAB_ICON_BYTES || icon.chars().any(|character| character.is_control()) {
        return None;
    }
    if icon.starts_with("data:image/") && icon.contains(',') {
        Some(icon)
    } else {
        None
    }
}

fn parse_stored_open_tabs_checked(contents: &str, now: u64) -> Option<Vec<OpenTab>> {
    let stored = serde_json::from_str::<StoredOpenTabsFile>(contents).ok()?;
    if stored.reported_at == 0 || now.saturating_sub(stored.reported_at) > OPEN_TABS_MAX_AGE_SECS {
        return None;
    }
    Some(
        stored
            .tabs
            .into_iter()
            .filter_map(|tab| {
                let url = tab.url.trim();
                if url.is_empty()
                    || url.len() > MAX_TAB_URL_BYTES
                    || !(url.starts_with("https://") || url.starts_with("http://"))
                    || url.chars().any(|character| character.is_control())
                {
                    return None;
                }
                let title: String = tab
                    .title
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(MAX_TAB_TITLE_CHARS)
                    .collect();
                Some(OpenTab {
                    url: url.to_string(),
                    title: (!title.is_empty()).then_some(title),
                    icon: sanitize_tab_icon(tab.icon),
                    active: tab.active,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
fn parse_stored_open_tabs(contents: &str, now: u64) -> Vec<OpenTab> {
    parse_stored_open_tabs_checked(contents, now).unwrap_or_default()
}

fn collect_open_tabs() -> Vec<OpenTab> {
    let Some(dir) = crate::integration::native_host_dir().map(|path| path.join("open_tabs")) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut reports: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() || metadata.len() > OPEN_TABS_MAX_FILE_BYTES {
                return None;
            }
            Some((metadata.modified().unwrap_or(UNIX_EPOCH), path))
        })
        .collect();
    // Newest reports first so stale files left by crashed hosts cannot crowd
    // out current reports.
    reports.sort_by_key(|report| std::cmp::Reverse(report.0));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut tabs = Vec::new();
    let mut fresh_reports = 0;
    for (_, path) in reports.into_iter().take(512) {
        if fresh_reports >= 64 {
            break;
        }
        let Ok(contents) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(report_tabs) = parse_stored_open_tabs_checked(&contents, now) {
            fresh_reports += 1;
            tabs.extend(report_tabs);
        }
    }
    tabs
}

fn merge_website_entries(
    existing_domains: &[String],
    bookmarks: &[(String, String)],
    open_tabs: &[OpenTab],
) -> Vec<WebsiteCandidate> {
    let mut merged: HashMap<String, WebsiteEntry> = HashMap::new();

    for domain in canonicalize_allowed_websites(existing_domains) {
        merge_website_entry(
            &mut merged,
            domain,
            SOURCE_ACTIVITY,
            WebsiteMerge::default(),
        );
    }

    for tab in open_tabs {
        let Some(domain) = bookmark_domain(&tab.url) else {
            continue;
        };
        // The active tab's title/icon wins over other tabs on the same domain.
        let rank = if tab.active { 3 } else { 2 };
        merge_website_entry(
            &mut merged,
            domain,
            SOURCE_TAB,
            WebsiteMerge {
                title: tab.title.clone(),
                title_rank: rank,
                icon: sanitize_tab_icon(tab.icon.clone()),
                icon_rank: rank,
                active: tab.active,
            },
        );
    }

    for (url, title) in bookmarks {
        let Some(domain) = bookmark_domain(url) else {
            continue;
        };
        merge_website_entry(
            &mut merged,
            domain,
            SOURCE_BOOKMARK,
            WebsiteMerge {
                title: Some(title.clone()),
                title_rank: 1,
                ..WebsiteMerge::default()
            },
        );
    }

    let mut candidates: Vec<WebsiteCandidate> = merged
        .into_iter()
        .map(|(domain, entry)| WebsiteCandidate {
            domain,
            title: entry.title,
            source: entry.source.to_string(),
            icon: entry.icon,
            active: entry.active,
        })
        .collect();
    candidates.sort_by(|a, b| {
        source_rank(&a.source)
            .cmp(&source_rank(&b.source))
            .then_with(|| b.active.cmp(&a.active))
            .then_with(|| a.domain.cmp(&b.domain))
    });
    candidates.truncate(2_000);
    candidates
}

#[cfg(windows)]
mod platform {
    use super::{
        canonical_exe, default_app_name, expand_env_vars, find_exe_in_install_location,
        merge_app_seeds, merge_website_entries, parse_executable_from_icon, strip_www,
        AppCandidate, AppSeed, WebsiteCandidate, MAX_TAB_ICON_BYTES,
        NAME_RANK_APP_PATHS_DESCRIPTION, NAME_RANK_RUNNING_DESCRIPTION, NAME_RANK_SHORTCUT,
        NAME_RANK_STEM, NAME_RANK_UNINSTALL, SOURCE_INSTALLED, SOURCE_RUNNING, SOURCE_SHORTCUT,
    };
    use base64::Engine as _;
    use rusqlite::{params, Connection, OpenFlags};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use windows::core::{Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, WIN32_FIND_DATAW};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, STGM_READ,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::UI::Shell::{
        ExtractIconExW, FOLDERID_CommonPrograms, FOLDERID_Programs, IShellLinkW, SHGetFileInfoW,
        SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT, SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON,
        SHGFI_LARGEICON, SHGFI_SMALLICON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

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
            let target_path = Path::new(&target);
            if !target_path.is_file()
                || !target_path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            let Some(exe) = target_path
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

    /// Resolves favicons for domains already shown in the picker from the
    /// local Chromium favicon cache. Only icons for the requested domains are
    /// read; no page URLs or history entries are returned or stored.
    fn chromium_cached_icons(domains: &[String]) -> HashMap<String, String> {
        static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut found = HashMap::new();
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
        let mut user_data_roots = Vec::new();
        if let Some(local) = local {
            user_data_roots.push(local.join(r"BraveSoftware\Brave-Browser\User Data"));
            user_data_roots.push(local.join(r"Microsoft\Edge\User Data"));
            user_data_roots.push(local.join(r"Google\Chrome\User Data"));
            user_data_roots.push(local.join(r"Chromium\User Data"));
        }
        if let Some(roaming) = roaming {
            user_data_roots.push(roaming.join(r"Opera Software\Opera Stable"));
        }

        for root in user_data_roots {
            if found.len() == domains.len() {
                break;
            }
            let mut profiles = vec![root.clone()];
            if let Ok(entries) = fs::read_dir(&root) {
                for entry in entries.flatten().take(64) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name == "Default" || name.starts_with("Profile ") {
                        profiles.push(entry.path());
                    }
                }
            }
            for profile in profiles {
                if found.len() == domains.len() {
                    break;
                }
                let source = profile.join("Favicons");
                let Ok(metadata) = fs::metadata(&source) else {
                    continue;
                };
                if !metadata.is_file() || metadata.len() > 128 * 1024 * 1024 {
                    continue;
                }
                let counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
                let copy = std::env::temp_dir().join(format!(
                    "zanshin-favicons-{}-{counter}.sqlite",
                    std::process::id()
                ));
                if fs::copy(&source, &copy).is_err() {
                    continue;
                }
                let wal_source = PathBuf::from(format!("{}-wal", source.to_string_lossy()));
                let wal_copy = PathBuf::from(format!("{}-wal", copy.to_string_lossy()));
                if wal_source.is_file() {
                    let _ = fs::copy(&wal_source, &wal_copy);
                }

                let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                if let Ok(connection) = Connection::open_with_flags(&copy, flags) {
                    // Prefix range predicates use Chromium's binary
                    // `icon_mapping_page_url_idx` index; LIKE would scan the
                    // whole mapping table for every missing domain.
                    let query = "SELECT b.image_data \
                                 FROM icon_mapping m \
                                 JOIN favicon_bitmaps b ON b.icon_id = m.icon_id \
                                 WHERE m.page_url >= ?1 AND m.page_url < ?2 \
                                   AND length(b.image_data) BETWEEN 1 AND 11000 \
                                 GROUP BY b.id \
                                 ORDER BY b.width DESC, b.last_updated DESC \
                                 LIMIT 8";
                    if let Ok(mut statement) = connection.prepare(query) {
                        for domain in domains {
                            if found.contains_key(domain) {
                                continue;
                            }
                            let bare = strip_www(domain.clone());
                            let hosts = vec![bare.clone(), format!("www.{bare}")];
                            'hosts: for host in hosts {
                                for scheme in ["https://", "http://"] {
                                    let lower = format!("{scheme}{host}/");
                                    // `'0'` is the next ASCII character after `'/'`.
                                    let upper = format!("{scheme}{host}0");
                                    let rows = statement.query_map(params![lower, upper], |row| {
                                        row.get::<_, Vec<u8>>(0)
                                    });
                                    let Ok(rows) = rows else {
                                        continue;
                                    };
                                    for bytes in rows.flatten() {
                                        if let Some(data_url) = favicon_data_url(&bytes) {
                                            found.insert(domain.clone(), data_url);
                                            break 'hosts;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                let _ = fs::remove_file(&copy);
                let _ = fs::remove_file(&wal_copy);
            }
        }
        found
    }

    pub(super) fn favicon_data_url(bytes: &[u8]) -> Option<String> {
        const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10];
        const ICO: &[u8] = &[0, 0, 1, 0];
        let mime = if bytes.starts_with(PNG) {
            "image/png"
        } else if bytes.starts_with(ICO) {
            "image/x-icon"
        } else {
            return None;
        };
        if bytes.len() > 11_000 {
            return None;
        }
        let data_url = format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        (data_url.len() <= MAX_TAB_ICON_BYTES).then_some(data_url)
    }

    static ICON_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

    fn icon_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
        ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn icon_for_path(path: &str) -> Option<String> {
        if let Ok(cache) = icon_cache().lock() {
            if let Some(cached) = cache.get(path) {
                return cached.clone();
            }
        }
        let icon = extract_icon_data_url(path);
        // Do not cache transient failures: a later picker refresh can retry.
        if icon.is_some() {
            if let Ok(mut cache) = icon_cache().lock() {
                cache.insert(path.to_string(), icon.clone());
            }
        }
        icon
    }

    fn shell_icon(wide: &[u16], flags: SHGFI_FLAGS) -> Option<HICON> {
        let mut info = SHFILEINFOW::default();
        // SAFETY: wide is null-terminated and info is a live out struct.
        let result = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            )
        };
        (result != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
    }

    fn executable_icon(wide: &[u16]) -> Option<HICON> {
        let mut large = HICON::default();
        let mut small = HICON::default();
        // SAFETY: wide is null-terminated and both out handles are live.
        let count = unsafe {
            ExtractIconExW(
                PCWSTR(wide.as_ptr()),
                0,
                Some(&mut large),
                Some(&mut small),
                1,
            )
        };
        if count == 0 {
            return None;
        }
        let chosen = if !large.is_invalid() {
            if !small.is_invalid() {
                // SAFETY: both handles were allocated by ExtractIconExW.
                let _ = unsafe { DestroyIcon(small) };
            }
            large
        } else {
            small
        };
        (!chosen.is_invalid()).then_some(chosen)
    }

    fn extract_icon_data_url(path: &str) -> Option<String> {
        let _com = ComGuard::new();
        let wide = to_wide(&path.replace('/', "\\"));
        let hicon = shell_icon(&wide, SHGFI_ICON | SHGFI_LARGEICON)
            .or_else(|| shell_icon(&wide, SHGFI_ICON | SHGFI_SMALLICON))
            .or_else(|| executable_icon(&wide));
        let icon_handle = hicon?;
        let icon = hicon_to_png_data_url(icon_handle);
        // SAFETY: icon_handle was returned by SHGetFileInfoW or ExtractIconExW.
        let _ = unsafe { DestroyIcon(icon_handle) };
        icon
    }

    fn hicon_to_png_data_url(hicon: HICON) -> Option<String> {
        let mut info = ICONINFO::default();
        // SAFETY: hicon is a live icon handle.
        unsafe { GetIconInfo(hicon, &mut info) }.ok()?;
        let color = info.hbmColor;
        let mask = info.hbmMask;
        let result = (|| {
            if color.is_invalid() {
                return None;
            }
            let mut bitmap = BITMAP::default();
            // SAFETY: color is a valid bitmap handle and bitmap is writable.
            let got = unsafe {
                GetObjectW(
                    HGDIOBJ(color.0),
                    std::mem::size_of::<BITMAP>() as i32,
                    Some(&mut bitmap as *mut BITMAP as *mut c_void),
                )
            };
            if got == 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 {
                return None;
            }
            let width = bitmap.bmWidth;
            let height = bitmap.bmHeight;
            if width > 256 || height > 256 {
                return None;
            }
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            // SAFETY: a memory DC is valid for GetDIBits and deleted below.
            let hdc = unsafe { CreateCompatibleDC(None) };
            if hdc.is_invalid() {
                return None;
            }
            // SAFETY: pixels is sized for width * height 32-bit pixels.
            let lines = unsafe {
                GetDIBits(
                    hdc,
                    color,
                    0,
                    height as u32,
                    Some(pixels.as_mut_ptr() as *mut c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            };
            // SAFETY: hdc came from CreateCompatibleDC(None).
            let _ = unsafe { DeleteDC(hdc) };
            if lines == 0 {
                return None;
            }
            bgra_to_rgba(&mut pixels);
            // Some older icons carry no alpha channel in the colour bitmap;
            // derive transparency from the AND mask instead.
            if pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
                match read_icon_mask_alpha(mask, width, height) {
                    Some(alphas) => {
                        for (pixel, alpha) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(alphas) {
                            pixel[3] = alpha;
                        }
                    }
                    None => {
                        for pixel in pixels.as_chunks_mut::<4>().0 {
                            pixel[3] = 255;
                        }
                    }
                }
            }
            let mut png_bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
            writer.finish().ok()?;
            Some(format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png_bytes)
            ))
        })();
        // SAFETY: GetIconInfo allocates both bitmaps; they are deleted once.
        unsafe {
            if !color.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(color.0));
            }
            if !mask.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(mask.0));
            }
        }
        result
    }

    fn read_icon_mask_alpha(mask: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
        if mask.is_invalid() || width <= 0 || height <= 0 {
            return None;
        }
        let stride = ((width + 31) / 32) * 4;
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 1;
        bmi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits = vec![0u8; stride as usize * height as usize];
        // SAFETY: a memory DC is valid for GetDIBits and deleted below.
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return None;
        }
        // SAFETY: bits is sized for the 1-bit stride and requested height.
        let lines = unsafe {
            GetDIBits(
                hdc,
                mask,
                0,
                height as u32,
                Some(bits.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: hdc came from CreateCompatibleDC(None).
        let _ = unsafe { DeleteDC(hdc) };
        if lines == 0 {
            return None;
        }
        let mut alphas = Vec::with_capacity((width * height) as usize);
        for row in 0..height as usize {
            for column in 0..width as usize {
                let byte = bits[row * stride as usize + column / 8];
                // AND-mask bits of 1 leave the background visible (transparent).
                let transparent = byte & (0x80 >> (column % 8)) != 0;
                alphas.push(if transparent { 0 } else { 255 });
            }
        }
        Some(alphas)
    }

    pub(super) fn bgra_to_rgba(pixels: &mut [u8]) {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }

    pub fn app_candidates() -> Result<Vec<AppCandidate>, String> {
        let mut seeds = Vec::new();
        collect_running(&mut seeds)?;
        collect_uninstall_entries(&mut seeds);
        collect_app_paths(&mut seeds);
        collect_shortcuts(&mut seeds);
        let mut candidates = merge_app_seeds(seeds);
        for candidate in &mut candidates {
            if let Some(path) = candidate.path.as_deref() {
                candidate.icon = icon_for_path(path);
            }
        }
        Ok(candidates)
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
        let open_tabs = super::collect_open_tabs();
        let mut candidates = merge_website_entries(existing_domains, &bookmarks, &open_tabs);
        let missing: Vec<String> = candidates
            .iter()
            .filter(|candidate| candidate.icon.is_none())
            .map(|candidate| candidate.domain.clone())
            .collect();
        if !missing.is_empty() {
            let cached = chromium_cached_icons(&missing);
            for candidate in &mut candidates {
                if candidate.icon.is_none() {
                    candidate.icon = cached.get(&candidate.domain).cloned();
                }
            }
        }
        candidates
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
    let open_tabs = collect_open_tabs();
    merge_website_entries(existing_domains, &bookmarks, &open_tabs)
}

#[cfg(test)]
mod tests {
    use super::{
        bookmark_domain, merge_app_seeds, merge_website_entries, parse_chrome_bookmarks,
        parse_executable_from_icon, parse_stored_open_tabs, AppSeed, OpenTab, NAME_RANK_SHORTCUT,
        NAME_RANK_UNINSTALL, SOURCE_ACTIVITY, SOURCE_BOOKMARK, SOURCE_INSTALLED, SOURCE_RUNNING,
        SOURCE_SHORTCUT, SOURCE_TAB,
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
        assert_eq!(
            parse_executable_from_icon("C:/Riot Games/Valorant/live/VALORANT.exe").as_deref(),
            Some(r"C:\Riot Games\Valorant\live\VALORANT.exe")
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
    fn cleans_app_names_and_hides_developer_and_system_tools() {
        let seed = |exe: &str, name: &str, path: Option<&str>| AppSeed {
            exe: exe.into(),
            name: Some(name.into()),
            name_rank: NAME_RANK_UNINSTALL,
            source: SOURCE_INSTALLED,
            path: path.map(str::to_string),
        };
        let candidates = merge_app_seeds(vec![
            seed(
                "python.exe",
                "Python 3.12",
                Some(r"C:\Users\me\AppData\Local\Programs\Python\Python312\python.exe"),
            ),
            seed(
                "pip.exe",
                "pip",
                Some(r"C:\Users\me\AppData\Local\Programs\Python\Python312\Scripts\pip.exe"),
            ),
            seed(
                "devenv.exe",
                "Visual Studio 2022",
                Some(
                    r"C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\devenv.exe",
                ),
            ),
            seed(
                "signtool.exe",
                "SignTool",
                Some(r"C:\Program Files (x86)\Windows Kits\10\bin\x64\signtool.exe"),
            ),
            seed("windbg.exe", "WinDbg", None),
            seed(
                "winsdksetup.exe",
                "Windows Software Development Kit - Windows 10.0.26100.6584",
                Some(r"C:\ProgramData\Package Cache\{sdk}\winsdksetup.exe"),
            ),
            seed(
                "vc_redist.x64.exe",
                "Microsoft Visual C++ v14 Redistributable (x64)",
                Some(r"C:\ProgramData\Package Cache\{vc}\VC_redist.x64.exe"),
            ),
            seed("bun.exe", "Bun", Some(r"C:\Users\me\.bun\bin\bun.exe")),
            seed(
                "node.exe",
                "Node.js",
                Some(r"C:\Program Files\nodejs\node.exe"),
            ),
            seed(
                "git-bash.exe",
                "Git Bash",
                Some(r"C:\Program Files\Git\git-bash.exe"),
            ),
            seed(
                "control.exe",
                "Administrative Tools",
                Some(r"C:\Windows\system32\control.exe"),
            ),
            seed("notepad.exe", "Notepad", None),
            seed("unins000.exe", "Ollama version 0.40.25", None),
            seed(
                "Code.exe",
                "Visual Studio Code",
                Some(r"C:\Program Files\Microsoft VS Code\Code.exe"),
            ),
            seed(
                "brave.exe",
                "Brave.exe",
                Some(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"),
            ),
            seed(
                "spotify.exe",
                "Spotify",
                Some(r"C:\Users\me\AppData\Roaming\Spotify\Spotify.exe"),
            ),
            seed(
                "msedge.exe",
                "Microsoft Edge",
                Some(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            ),
            seed(
                "olk.exe",
                "Microsoft Outlook",
                Some(
                    r"C:\Program Files\WindowsApps\Microsoft.OutlookForWindows_1.0_x64__8wekyb3d8bbwe\olk.exe",
                ),
            ),
            seed(
                "ms-teams.exe",
                "Microsoft Teams",
                Some(r"C:\Program Files\WindowsApps\MSTeams_1.0_x64__8wekyb3d8bbwe\ms-teams.exe"),
            ),
        ]);

        assert_eq!(
            candidates
                .iter()
                .map(|candidate| (candidate.exe.as_str(), candidate.name.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("brave.exe", "Brave"),
                ("msedge.exe", "Microsoft Edge"),
                ("olk.exe", "Microsoft Outlook"),
                ("ms-teams.exe", "Microsoft Teams"),
                ("spotify.exe", "Spotify"),
                ("code.exe", "Visual Studio Code"),
            ]
        );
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
            &[],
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
    }

    #[test]
    fn offers_no_static_suggested_websites() {
        let candidates = merge_website_entries(&[], &[], &[]);
        assert!(candidates.is_empty());
    }

    #[test]
    fn merges_open_tabs_with_icons_and_active_first() {
        let icon = "data:image/png;base64,AAAA".to_string();
        let open_tabs = vec![
            OpenTab {
                url: "https://alpha.example/page".into(),
                title: Some("Alpha".into()),
                icon: None,
                active: false,
            },
            OpenTab {
                url: "https://www.Example.org/a".into(),
                title: Some("Inactive example".into()),
                icon: None,
                active: false,
            },
            OpenTab {
                url: "https://example.org/b".into(),
                title: Some("Active example".into()),
                icon: Some(icon.clone()),
                active: true,
            },
        ];
        let bookmarks = vec![(
            "https://example.org/bookmark".to_string(),
            "Bookmark title".to_string(),
        )];
        let candidates = merge_website_entries(&[], &bookmarks, &open_tabs);
        let tabs: Vec<_> = candidates
            .iter()
            .filter(|candidate| candidate.source == SOURCE_TAB)
            .collect();
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].domain, "example.org");
        assert!(tabs[0].active);
        assert_eq!(tabs[0].title.as_deref(), Some("Active example"));
        assert_eq!(tabs[0].icon.as_deref(), Some(icon.as_str()));
        assert_eq!(tabs[1].domain, "alpha.example");
        assert!(!tabs[1].active);
        assert!(candidates
            .iter()
            .filter(|candidate| candidate.domain == "example.org")
            .all(|candidate| candidate.icon.is_some()));
    }

    #[test]
    fn parses_fresh_open_tab_reports_and_drops_stale_or_invalid_tabs() {
        let contents = r#"{
            "reported_at": 1000,
            "tabs": [
                {
                    "url": "https://example.com/",
                    "title": " Example ",
                    "active": true,
                    "icon": "data:image/png;base64,AAAA"
                },
                {"url": "file:///secret", "title": "Bad"},
                {"url": "https://not-icon.example/", "icon": "javascript:alert(1)"}
            ]
        }"#;
        let tabs = parse_stored_open_tabs(contents, 1100);
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].url, "https://example.com/");
        assert_eq!(tabs[0].title.as_deref(), Some("Example"));
        assert_eq!(tabs[0].icon.as_deref(), Some("data:image/png;base64,AAAA"));
        assert!(tabs[0].active);
        assert_eq!(tabs[1].icon, None);
        assert!(parse_stored_open_tabs(contents, 2000).is_empty());
        assert!(parse_stored_open_tabs(contents, 1121).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn extracts_png_icon_for_an_executable() {
        let exe = std::env::current_exe().expect("test executable path");
        let icon = super::platform::icon_for_path(&exe.to_string_lossy()).expect("icon data URL");
        assert!(icon.starts_with("data:image/png;base64,"));
    }

    #[cfg(windows)]
    #[test]
    fn encodes_cached_favicon_blobs() {
        let png = [137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3];
        let ico = [0, 0, 1, 0, 1, 0];
        assert!(super::platform::favicon_data_url(&png)
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(super::platform::favicon_data_url(&ico)
            .unwrap()
            .starts_with("data:image/x-icon;base64,"));
        assert_eq!(super::platform::favicon_data_url(b"<html>"), None);
        assert_eq!(super::platform::favicon_data_url(&[0; 12_000]), None);
    }

    #[cfg(windows)]
    #[test]
    fn converts_bgra_pixels_to_rgba() {
        let mut pixels = vec![10, 20, 30, 255, 1, 2, 3, 4];
        super::platform::bgra_to_rgba(&mut pixels);
        assert_eq!(pixels, vec![30, 20, 10, 255, 3, 2, 1, 4]);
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
