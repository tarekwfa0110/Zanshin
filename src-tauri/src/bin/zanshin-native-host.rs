use prodblock_lib::canonicalize_allowed_websites;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::path::PathBuf;

const HOST_NAME: &str = "com.tarek.zanshin";
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_REPORTED_TABS: usize = 200;
const MAX_TAB_URL_BYTES: usize = 4096;
const MAX_TAB_TITLE_CHARS: usize = 300;
const MAX_TAB_ICON_BYTES: usize = 16_000;

#[derive(Deserialize)]
struct Request {
    #[serde(rename = "type")]
    message_type: String,
    #[serde(default)]
    tabs: Vec<IncomingTab>,
}

#[derive(Deserialize)]
struct IncomingTab {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct OpenTab {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    active: bool,
}

#[derive(Deserialize)]
struct StoredSession {
    session_id: String,
    ends_at: u64,
    #[serde(default)]
    paused_at: Option<u64>,
    activity: StoredActivity,
}

#[derive(Deserialize)]
struct StoredActivity {
    #[serde(default)]
    allowed_websites: Vec<String>,
}

#[derive(Serialize)]
struct Response {
    ok: bool,
    active: bool,
    session_id: Option<String>,
    ends_at: Option<u64>,
    allowed_websites: Vec<String>,
    error: Option<String>,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn native_host_dir() -> Result<PathBuf, String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| "LOCALAPPDATA is not available.".to_string())?;
    Ok(PathBuf::from(local_app_data)
        .join("Zanshin")
        .join("NativeMessaging"))
}

fn extension_id_from_args(args: &[String]) -> Result<String, String> {
    let origin = args
        .first()
        .map(|arg| arg.trim())
        .filter(|arg| !arg.is_empty())
        .ok_or_else(|| "Browser did not provide an extension origin.".to_string())?;
    if let Some(rest) = origin.strip_prefix("chrome-extension://") {
        let id = rest.trim_end_matches('/');
        if id.contains('/') {
            return Err("Unexpected native messaging origin.".to_string());
        }
        if id.len() != 32 || !id.bytes().all(|byte| (b'a'..=b'p').contains(&byte)) {
            return Err("Invalid extension origin.".to_string());
        }
        return Ok(id.to_string());
    }

    // Firefox passes the path of the native messaging manifest as the first
    // argument and the calling add-on ID as the second.
    let addon_id = args
        .get(1)
        .map(|arg| arg.trim())
        .filter(|arg| !arg.is_empty())
        .ok_or_else(|| "Browser did not provide an add-on ID.".to_string())?;
    if addon_id.len() > 255
        || addon_id
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '/' || ch == '\\')
    {
        return Err("Invalid add-on ID.".to_string());
    }
    Ok(addon_id.to_string())
}

fn verify_extension_registered(id: &str) -> Result<(), String> {
    let allowed_path = native_host_dir()?.join("allowed-extension-ids.txt");
    let allowed = std::fs::read_to_string(allowed_path)
        .map_err(|_| "Native host is not registered. Run install-native-host.ps1.".to_string())?;
    if !allowed.lines().any(|allowed_id| allowed_id.trim() == id) {
        return Err("This extension ID is not registered with Zanshin.".to_string());
    }
    Ok(())
}

/// Best-effort heartbeat so the desktop app can show that the extension has
/// connected. Never fails the request if the file cannot be written.
fn record_connection(extension_id: &str) {
    let Ok(dir) = native_host_dir() else {
        return;
    };
    let payload = serde_json::json!({
        "extension_id": extension_id,
        "last_seen": now_unix(),
    });
    if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
        let _ = std::fs::write(dir.join("last_connection.json"), bytes);
    }
}

fn verify_extension_origin() -> Result<String, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let id = extension_id_from_args(&args)?;
    verify_extension_registered(&id)?;
    Ok(id)
}

fn sanitize_reported_tabs(tabs: Vec<IncomingTab>) -> Vec<OpenTab> {
    tabs.into_iter()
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
                .trim()
                .chars()
                .filter(|character| !character.is_control())
                .take(MAX_TAB_TITLE_CHARS)
                .collect();
            let title = (!title.is_empty()).then_some(title);
            let icon = tab.icon.and_then(|icon| {
                let icon = icon.trim();
                if icon.len() > MAX_TAB_ICON_BYTES
                    || icon.chars().any(|character| character.is_control())
                {
                    return None;
                }
                if icon.starts_with("data:image/") && icon.contains(',') {
                    Some(icon.to_string())
                } else {
                    None
                }
            });
            Some(OpenTab {
                url: url.to_string(),
                title,
                icon,
                active: tab.active,
            })
        })
        .take(MAX_REPORTED_TABS)
        .collect()
}

fn open_tabs_file_path(extension_id: &str) -> Result<PathBuf, String> {
    let safe: String = extension_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '@') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let dir = native_host_dir()?.join("open_tabs");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Failed to create open tabs directory: {error}"))?;
    Ok(dir.join(format!("{safe}-{}.json", std::process::id())))
}

fn write_open_tabs(extension_id: &str, tabs: Vec<IncomingTab>) -> Result<(), String> {
    let tabs = sanitize_reported_tabs(tabs);
    let path = open_tabs_file_path(extension_id)?;
    let payload = serde_json::json!({
        "reported_at": now_unix(),
        "extension_id": extension_id,
        "tabs": tabs,
    });
    let bytes = serde_json::to_vec(&payload)
        .map_err(|error| format!("Failed to serialize open tabs: {error}"))?;
    let temp_path = path.with_extension("tmp");
    std::fs::write(&temp_path, &bytes)
        .map_err(|error| format!("Failed to write open tabs: {error}"))?;
    replace_file(&temp_path, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temp_path);
        format!("Failed to store open tabs: {error}")
    })
}

#[cfg(windows)]
fn replace_file(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let wide = |path: &std::path::Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let source = wide(from);
    let destination = wide(to);
    // SAFETY: both paths are null-terminated, live wide strings.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_file(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

struct OpenTabsCleanup(Option<PathBuf>);

impl Drop for OpenTabsCleanup {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn active_session_file() -> Result<PathBuf, String> {
    let roaming =
        std::env::var_os("APPDATA").ok_or_else(|| "APPDATA is not available.".to_string())?;
    Ok(PathBuf::from(roaming)
        .join("com.tarek.prodblock")
        .join("active_session.json"))
}

fn read_session_state() -> Response {
    let path = match active_session_file() {
        Ok(path) => path,
        Err(error) => return error_response(error),
    };

    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return inactive_response(),
        Err(error) => return error_response(format!("Cannot read Zanshin session: {error}")),
    };

    let session: StoredSession = match serde_json::from_str(&contents) {
        Ok(session) => session,
        Err(error) => return error_response(format!("Zanshin session data is invalid: {error}")),
    };

    if session.paused_at.is_some() || session.ends_at <= now_unix() {
        return inactive_response();
    }

    Response {
        ok: true,
        active: true,
        session_id: Some(session.session_id),
        ends_at: Some(session.ends_at),
        allowed_websites: canonicalize_allowed_websites(&session.activity.allowed_websites),
        error: None,
    }
}

fn inactive_response() -> Response {
    Response {
        ok: true,
        active: false,
        session_id: None,
        ends_at: None,
        allowed_websites: Vec::new(),
        error: None,
    }
}

fn error_response(error: String) -> Response {
    Response {
        ok: false,
        active: false,
        session_id: None,
        ends_at: None,
        allowed_websites: Vec::new(),
        error: Some(error),
    }
}

fn write_response(writer: &mut impl Write, response: &Response) -> io::Result<()> {
    let payload = serde_json::to_vec(response)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if payload.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Response is too large.",
        ));
    }
    writer.write_all(&(payload.len() as u32).to_ne_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()
}

fn run() -> Result<(), String> {
    let extension_id = verify_extension_origin()?;
    record_connection(&extension_id);
    let _open_tabs_cleanup = OpenTabsCleanup(open_tabs_file_path(&extension_id).ok());
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut last_heartbeat = std::time::Instant::now();

    loop {
        if last_heartbeat.elapsed() >= std::time::Duration::from_secs(10) {
            record_connection(&extension_id);
            last_heartbeat = std::time::Instant::now();
        }
        let mut length = [0_u8; 4];
        match reader.read_exact(&mut length) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(format!("Failed to read native message length: {error}")),
        }

        let message_length = u32::from_ne_bytes(length) as usize;
        if message_length == 0 || message_length > MAX_MESSAGE_BYTES {
            return Err("Native message length is invalid.".to_string());
        }

        let mut payload = vec![0_u8; message_length];
        reader
            .read_exact(&mut payload)
            .map_err(|error| format!("Failed to read native message: {error}"))?;
        verify_extension_registered(&extension_id)?;

        let request: Request = serde_json::from_slice(&payload)
            .map_err(|error| format!("Invalid native message: {error}"))?;
        let response = if request.message_type == "get_state" {
            read_session_state()
        } else if request.message_type == "report_tabs" {
            if let Err(error) = write_open_tabs(&extension_id, request.tabs) {
                eprintln!("{HOST_NAME}: {error}");
            }
            read_session_state()
        } else {
            error_response("Unsupported native messaging request.".to_string())
        };
        write_response(&mut writer, &response)
            .map_err(|error| format!("Failed to write native response: {error}"))?;
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{HOST_NAME}: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{extension_id_from_args, sanitize_reported_tabs, IncomingTab};

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn sanitizes_reported_open_tabs() {
        let icon = format!("data:image/png;base64,{}", "a".repeat(32));
        let tabs = sanitize_reported_tabs(vec![
            IncomingTab {
                url: "https://example.com/page".into(),
                title: "  Example  ".into(),
                icon: Some(icon.clone()),
                active: true,
            },
            IncomingTab {
                url: "javascript:alert(1)".into(),
                title: "Bad".into(),
                icon: None,
                active: false,
            },
            IncomingTab {
                url: "http://plain.example/".into(),
                title: "x".repeat(400),
                icon: Some("data:text/html,bad".into()),
                active: false,
            },
            IncomingTab {
                url: "https://remote-icon.example/".into(),
                title: String::new(),
                icon: Some("https://cdn.example/favicon.ico".into()),
                active: false,
            },
        ]);
        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs[0].url, "https://example.com/page");
        assert_eq!(tabs[0].title.as_deref(), Some("Example"));
        assert_eq!(tabs[0].icon.as_deref(), Some(icon.as_str()));
        assert!(tabs[0].active);
        assert_eq!(tabs[1].url, "http://plain.example/");
        assert_eq!(tabs[1].title.as_ref().unwrap().chars().count(), 300);
        assert_eq!(tabs[1].icon, None);
        assert_eq!(tabs[2].title, None);
        assert_eq!(tabs[2].icon, None);
    }

    #[test]
    fn parses_chromium_extension_origin() {
        assert_eq!(
            extension_id_from_args(&args(&[
                "chrome-extension://lkbplcbpiehlnfogkiajohhngibfjieg/"
            ]))
            .unwrap(),
            "lkbplcbpiehlnfogkiajohhngibfjieg"
        );
    }

    #[test]
    fn parses_firefox_manifest_and_addon_id() {
        assert_eq!(
            extension_id_from_args(&args(&[
                r"C:\Users\test\AppData\Local\Zanshin\NativeMessaging\com.tarek.zanshin.firefox.json",
                "zanshin-focus-guard@zanshin.local",
            ]))
            .unwrap(),
            "zanshin-focus-guard@zanshin.local"
        );
    }

    #[test]
    fn rejects_invalid_host_arguments() {
        assert!(extension_id_from_args(&args(&[])).is_err());
        assert!(extension_id_from_args(&args(&["chrome-extension://short/"])).is_err());
        assert!(extension_id_from_args(&args(&[
            "chrome-extension://zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz/"
        ]))
        .is_err());
        assert!(extension_id_from_args(&args(&["chrome-extension://abc/def/"])).is_err());
        assert!(extension_id_from_args(&args(&["manifest.json"])).is_err());
        assert!(extension_id_from_args(&args(&["manifest.json", "   "])).is_err());
        assert!(extension_id_from_args(&args(&["manifest.json", "bad id"])).is_err());
        assert!(extension_id_from_args(&args(&["manifest.json", "bad/id"])).is_err());
    }
}
