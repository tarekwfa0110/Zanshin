//! Direct Win32 calls used for app enforcement and (later) pickers.
//!
//! All `unsafe` blocks below carry a `// SAFETY:` note describing why the
//! call and its raw pointers are sound.

use crate::session::{CloseRequest, ScannedApp, WindowPlacement};
use std::{
    collections::HashMap,
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    time::{Duration, Instant},
};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE, HWND, LPARAM,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWM_CLOAKED_SHELL};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
    WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    IsZoomed, PostMessageW, SetForegroundWindow, SetWindowPlacement, ShowWindow, GWL_STYLE,
    GW_OWNER, SHOW_WINDOW_CMD, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWNORMAL, WINDOWPLACEMENT,
    WINDOWPLACEMENT_FLAGS, WM_CLOSE, WS_CAPTION, WS_THICKFRAME,
};

const STILL_ACTIVE_CODE: u32 = 259;

/// Windows APIs return `HRESULT_FROM_WIN32(code)` when wrapped in
/// `windows_core::Result`.
fn hresult_from_win32(code: u32) -> u32 {
    0x8007_0000 | code
}

fn is_win32_error(error: &windows::core::Error, code: u32) -> bool {
    error.code().0 as u32 == hresult_from_win32(code)
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn filetime_to_i64(filetime: FILETIME) -> i64 {
    (((filetime.dwHighDateTime as u64) << 32) | filetime.dwLowDateTime as u64) as i64
}

fn wide_to_string(wide: &[u16]) -> String {
    let end = wide
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn process_creation_time(handle: HANDLE) -> Option<i64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the handle is valid for the lifetime of the wrapper and all
    // FILETIME pointers point to live stack values.
    unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(filetime_to_i64(creation))
}

fn process_image_path(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: OpenProcess requested PROCESS_QUERY_LIMITED_INFORMATION, the
    // buffer is valid for `length` UTF-16 units, and the pointer is live.
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    if length == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(
        &buffer[..(length as usize).min(buffer.len())],
    ))
}

fn process_is_active(handle: HANDLE) -> bool {
    let mut exit_code = 0u32;
    // SAFETY: the handle is valid for the lifetime of the wrapper.
    if unsafe { GetExitCodeProcess(handle, &mut exit_code) }.is_err() {
        return false;
    }
    exit_code == STILL_ACTIVE_CODE
}

fn open_matching_process(
    pid: u32,
    expected_created_at: i64,
    access: PROCESS_ACCESS_RIGHTS,
) -> Option<OwnedHandle> {
    // SAFETY: OpenProcess has no pointer arguments and returns a fresh handle
    // wrapped in OwnedHandle so it is always closed.
    let handle = OwnedHandle(unsafe { OpenProcess(access, false, pid) }.ok()?);
    if process_creation_time(handle.0) != Some(expected_created_at) {
        return None;
    }
    if !process_is_active(handle.0) {
        return None;
    }
    Some(handle)
}

fn process_still_running(pid: u32, expected_created_at: i64) -> bool {
    // SAFETY: OpenProcess has no pointer arguments and the returned handle is
    // wrapped so it is always closed.
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(raw) => {
            let handle = OwnedHandle(raw);
            match process_creation_time(handle.0) {
                Some(created_at) => {
                    created_at == expected_created_at && process_is_active(handle.0)
                }
                None => false,
            }
        }
        Err(error) => {
            // OpenProcess reports ERROR_INVALID_PARAMETER when no process with
            // this pid exists. Other failures (for example access denied) are
            // not proof of exit, so keep treating the instance as alive.
            !is_win32_error(&error, ERROR_INVALID_PARAMETER.0)
        }
    }
}

/// DWM-cloaked windows (for example suspended UWP frames or hidden app
/// windows) can still report `IsWindowVisible`. Windows on other virtual
/// desktops are shell-cloaked, so they must stay visible to enforcement.
fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: hwnd is valid and cloaked is a live u32 matching the size
    // passed to DwmGetWindowAttribute.
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    if result.is_err() {
        return false;
    }
    cloaked != 0 && (cloaked & DWM_CLOAKED_SHELL) == 0
}

struct VisibleWindows {
    by_pid: HashMap<u32, (HWND, bool)>,
}

fn visible_windows_by_pid() -> Result<HashMap<u32, HWND>, String> {
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut VisibleWindows passed synchronously to
        // EnumWindows below, and the callback only runs during that call.
        let windows = unsafe { &mut *(lparam.0 as *mut VisibleWindows) };
        // SAFETY: hwnd is provided by EnumWindows and is only queried.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_window_cloaked(hwnd) {
            return BOOL(1);
        }
        let mut pid = 0u32;
        // SAFETY: hwnd is a valid window handle and pid points to a live value.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return BOOL(1);
        }
        // SAFETY: hwnd is valid; IsWindowEnabled only reads window state.
        let enabled = unsafe { IsWindowEnabled(hwnd) }.as_bool();
        windows
            .by_pid
            .entry(pid)
            .and_modify(|(existing, existing_enabled)| {
                if enabled && !*existing_enabled {
                    *existing = hwnd;
                    *existing_enabled = true;
                }
            })
            .or_insert((hwnd, enabled));
        BOOL(1)
    }

    let mut windows = VisibleWindows {
        by_pid: HashMap::new(),
    };
    // SAFETY: the callback and the pointer to `windows` remain valid for the
    // synchronous EnumWindows call.
    unsafe {
        EnumWindows(
            Some(callback),
            LPARAM(&mut windows as *mut VisibleWindows as isize),
        )
    }
    .map_err(|error| format!("Could not enumerate windows: {error}"))?;
    Ok(windows
        .by_pid
        .into_iter()
        .map(|(pid, (hwnd, _enabled))| (pid, hwnd))
        .collect())
}

fn visible_windows_for_pid(pid: u32) -> Vec<HWND> {
    struct PidWindowList {
        pid: u32,
        windows: Vec<HWND>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut PidWindowList passed synchronously to
        // EnumWindows below.
        let list = unsafe { &mut *(lparam.0 as *mut PidWindowList) };
        // SAFETY: hwnd is provided by EnumWindows and is only queried.
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_window_cloaked(hwnd) {
            return BOOL(1);
        }
        let mut owner_pid = 0u32;
        // SAFETY: hwnd is valid and owner_pid points to a live value.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner_pid)) };
        if owner_pid == list.pid {
            list.windows.push(hwnd);
        }
        BOOL(1)
    }

    let mut list = PidWindowList {
        pid,
        windows: Vec::new(),
    };
    // SAFETY: the callback and pointer to `list` remain valid for the
    // synchronous EnumWindows call.
    let _ = unsafe {
        EnumWindows(
            Some(callback),
            LPARAM(&mut list as *mut PidWindowList as isize),
        )
    };
    list.windows
}

fn window_is_enabled(hwnd: HWND) -> bool {
    // SAFETY: hwnd is valid; IsWindowEnabled only reads window state.
    unsafe { IsWindowEnabled(hwnd) }.as_bool()
}

fn window_is_unowned(hwnd: HWND) -> bool {
    // SAFETY: hwnd is valid; GetWindow only reads relationship state.
    unsafe { GetWindow(hwnd, GW_OWNER) }.is_err()
}

fn window_has_frame(hwnd: HWND) -> bool {
    // SAFETY: hwnd is valid; GetWindowLongW only reads window state.
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    style & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0
}

fn choose_main_window(pid: u32) -> Option<HWND> {
    let mut best: Option<(HWND, u8)> = None;
    for hwnd in visible_windows_for_pid(pid) {
        let score = u8::from(window_is_enabled(hwnd)) * 4
            + u8::from(window_is_unowned(hwnd)) * 2
            + u8::from(window_has_frame(hwnd));
        if best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((hwnd, score));
        }
    }
    best.map(|(hwnd, _)| hwnd)
}

/// Windows that should receive the graceful close request. Prefer every
/// visible, enabled, unowned top-level window (each unsaved document window
/// gets its own save prompt); fall back to delayed/disabled visible windows
/// when an app has no such window.
fn close_request_windows(pid: u32) -> Vec<HWND> {
    let windows = visible_windows_for_pid(pid);
    let primary: Vec<HWND> = windows
        .iter()
        .copied()
        .filter(|&hwnd| window_is_enabled(hwnd) && window_is_unowned(hwnd))
        .collect();
    if !primary.is_empty() {
        return primary;
    }
    let enabled: Vec<HWND> = windows
        .iter()
        .copied()
        .filter(|&hwnd| window_is_enabled(hwnd))
        .collect();
    if !enabled.is_empty() {
        return enabled;
    }
    windows.into_iter().take(1).collect()
}

/// A real framed main window, used so saved placement is not applied to an
/// early splash screen. A frameless splash can still appear alongside it.
fn choose_restorable_window(pid: u32) -> Option<HWND> {
    let mut best: Option<(HWND, bool)> = None;
    for hwnd in visible_windows_for_pid(pid) {
        if !window_is_unowned(hwnd) || !window_has_frame(hwnd) {
            continue;
        }
        let enabled = window_is_enabled(hwnd);
        if best.is_none_or(|(_, best_enabled)| enabled && !best_enabled) {
            best = Some((hwnd, enabled));
        }
    }
    best.map(|(hwnd, _)| hwnd)
}

fn window_title(hwnd: HWND) -> Option<String> {
    // SAFETY: hwnd is a valid window handle.
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return None;
    }
    let mut buffer = vec![0u16; length as usize + 1];
    // SAFETY: buffer is valid for the requested length and the handle was
    // checked above.
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&buffer[..copied as usize]);
    let trimmed = title.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn list_windowed_processes(exempt_browsers: bool) -> Result<Vec<ScannedApp>, String> {
    let windows = visible_windows_by_pid()?;
    let self_pid = std::process::id();
    // SAFETY: CreateToolhelp32Snapshot has no pointer arguments and the
    // returned handle is valid or an error.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|error| format!("Could not enumerate processes: {error}"))?;
    let snapshot = OwnedHandle(snapshot);
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    // SAFETY: snapshot is valid and entry is a live, correctly sized struct.
    unsafe { Process32FirstW(snapshot.0, &mut entry) }
        .map_err(|error| format!("Could not enumerate processes: {error}"))?;
    loop {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != self_pid {
            if let Some(&hwnd) = windows.get(&pid) {
                if let Some(process) = describe_process(pid, &entry, hwnd, exempt_browsers) {
                    processes.push(process);
                }
            }
        }
        // SAFETY: snapshot remains valid and entry is writable.
        match unsafe { Process32NextW(snapshot.0, &mut entry) } {
            Ok(()) => {}
            Err(error) if is_win32_error(&error, ERROR_NO_MORE_FILES.0) => break,
            Err(error) => return Err(format!("Could not enumerate processes: {error}")),
        }
    }
    Ok(processes)
}

fn describe_process(
    pid: u32,
    _entry: &PROCESSENTRY32W,
    hwnd: HWND,
    exempt_browsers: bool,
) -> Option<ScannedApp> {
    // SAFETY: OpenProcess has no pointer arguments and the result is wrapped.
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let created_at = process_creation_time(handle.0)?;
    let path = process_image_path(handle.0);
    // Derive the name from the opened handle's image path, never from the
    // snapshot entry: a PID reused between snapshot and OpenProcess would
    // otherwise pair one process's name with another's identity.
    let mut name = path
        .as_deref()
        .and_then(|value| Path::new(value).file_name())
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.is_empty() {
        name = wide_to_string(&_entry.szExeFile).to_lowercase();
    }
    if name.is_empty() {
        return None;
    }
    let trusted_browser = exempt_browsers
        && path
            .as_deref()
            .is_some_and(|path| crate::session::is_trusted_browser(&name, path));
    Some(ScannedApp {
        id: pid,
        created_at,
        name,
        path,
        title: window_title(hwnd),
        trusted_browser,
    })
}

pub(crate) fn request_close(pid: u32, created_at_at_scan: i64) -> CloseRequest {
    let Some(handle) =
        open_matching_process(pid, created_at_at_scan, PROCESS_QUERY_LIMITED_INFORMATION)
    else {
        return CloseRequest::skipped();
    };
    let targets = close_request_windows(pid);
    if targets.is_empty() {
        let _ = handle;
        return CloseRequest::skipped();
    }
    let placement = choose_main_window(pid).and_then(capture_window_placement);
    let mut posted = false;
    for hwnd in targets {
        // SAFETY: hwnd came from EnumWindows for this live pid and the close
        // message carries no pointers.
        if unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok() {
            posted = true;
        }
    }
    let _ = handle;
    if posted {
        CloseRequest {
            requested: true,
            placement,
        }
    } else {
        CloseRequest::skipped()
    }
}

pub(crate) fn terminate(pid: u32, created_at_at_scan: i64) -> bool {
    // Identity-matched termination intentionally does not require a visible
    // window: the instance was windowed when the close request started, and
    // hiding to the tray must not let it escape the grace-period kill.
    let Some(handle) = open_matching_process(
        pid,
        created_at_at_scan,
        PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
    ) else {
        return false;
    };
    // SAFETY: the handle was opened with PROCESS_TERMINATE and identity was
    // verified above; a non-zero exit code marks forced termination.
    unsafe { TerminateProcess(handle.0, 1) }.is_ok()
}

pub(crate) fn confirm_process_exits(identities: &[(u32, i64)]) -> Vec<(u32, i64)> {
    identities
        .iter()
        .copied()
        .filter(|&(pid, created_at)| !process_still_running(pid, created_at))
        .collect()
}

fn capture_window_placement(hwnd: HWND) -> Option<WindowPlacement> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: hwnd is a valid window handle and placement is live.
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    let mut window_rect = RECT::default();
    // SAFETY: hwnd is valid and window_rect is live.
    unsafe { GetWindowRect(hwnd, &mut window_rect) }.ok()?;
    // SAFETY: hwnd is valid; MonitorFromWindow only reads window state.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: monitor is a valid monitor handle (or the nearest fallback) and
    // info is live with cbSize initialized.
    let has_monitor = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();

    // Prefer the window's actual state flags so restored maximized/minimized
    // windows return to the same state even when the placement's showCmd is
    // stale after a WM_CLOSE request.
    // SAFETY: hwnd is valid; IsZoomed/IsIconic only read window state.
    let show_cmd = if unsafe { IsZoomed(hwnd) }.as_bool() {
        SW_SHOWMAXIMIZED.0 as u32
    // SAFETY: hwnd is valid; IsIconic only reads window state.
    } else if unsafe { IsIconic(hwnd) }.as_bool() {
        SW_SHOWMINIMIZED.0 as u32
    } else {
        placement.showCmd
    };

    let normal = if placement.rcNormalPosition.right > placement.rcNormalPosition.left
        && placement.rcNormalPosition.bottom > placement.rcNormalPosition.top
    {
        placement.rcNormalPosition
    } else {
        window_rect
    };
    let work = if has_monitor {
        info.rcWork
    } else {
        RECT::default()
    };

    Some(WindowPlacement {
        show_cmd,
        flags: placement.flags.0,
        min_x: placement.ptMinPosition.x,
        min_y: placement.ptMinPosition.y,
        max_x: placement.ptMaxPosition.x,
        max_y: placement.ptMaxPosition.y,
        normal_left: normal.left,
        normal_top: normal.top,
        normal_right: normal.right,
        normal_bottom: normal.bottom,
        work_left: work.left,
        work_top: work.top,
        work_right: work.right,
        work_bottom: work.bottom,
    })
}

/// Best-effort restoration of a closed app's window placement. The app may
/// create its main window shortly after spawn, or hand off to an existing
/// instance (single-instance apps); in the latter case no new window appears
/// for this pid and restoration is silently skipped.
pub(crate) fn restore_window_placement_for_pid(pid: u32, placement: &WindowPlacement) {
    // Apps commonly create their main window after a short splash or init
    // delay; poll for a few seconds before giving up.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(hwnd) = choose_restorable_window(pid) {
            apply_window_placement(hwnd, placement);
            return;
        }
        if Instant::now() >= deadline {
            // No framed main window appeared; fall back to whatever visible
            // window exists at the deadline.
            if let Some(hwnd) = choose_main_window(pid) {
                apply_window_placement(hwnd, placement);
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn apply_window_placement(hwnd: HWND, placement: &WindowPlacement) {
    let window_placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        flags: WINDOWPLACEMENT_FLAGS(placement.flags),
        showCmd: placement.show_cmd,
        ptMinPosition: windows::Win32::Foundation::POINT {
            x: placement.min_x,
            y: placement.min_y,
        },
        ptMaxPosition: windows::Win32::Foundation::POINT {
            x: placement.max_x,
            y: placement.max_y,
        },
        rcNormalPosition: RECT {
            left: placement.normal_left,
            top: placement.normal_top,
            right: placement.normal_right,
            bottom: placement.normal_bottom,
        },
    };
    if !(window_placement.rcNormalPosition.right > window_placement.rcNormalPosition.left
        && window_placement.rcNormalPosition.bottom > window_placement.rcNormalPosition.top)
    {
        return;
    }
    // SAFETY: hwnd is a valid window handle and window_placement is live.
    if unsafe { SetWindowPlacement(hwnd, &window_placement) }.is_err() {
        return;
    }
    let show_cmd = match placement.show_cmd {
        value if value == SW_SHOWMAXIMIZED.0 as u32 => SW_SHOWMAXIMIZED,
        value if value == SW_SHOWMINIMIZED.0 as u32 => SW_SHOWMINIMIZED,
        _ => SW_SHOWNORMAL,
    };
    // SAFETY: hwnd is valid; ShowWindow only changes the window's show state.
    let _ = unsafe { ShowWindow(hwnd, SHOW_WINDOW_CMD(show_cmd.0)) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
}

/// Reads a string from the file's signed version resource. The Authenticode
/// signature covers the version resource, so matching `OriginalFilename`
/// against the expected browser executable rejects other signed binaries that
/// were merely renamed to `chrome.exe` or `msedge.exe`.
pub(crate) fn file_version_string(path: &Path, name: &str) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: wide is null-terminated; no other pointer is passed.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: buffer is valid for `size` bytes and wide is null-terminated.
    unsafe {
        GetFileVersionInfoW(
            PCWSTR(wide.as_ptr()),
            Some(0),
            size,
            buffer.as_mut_ptr() as *mut c_void,
        )
    }
    .ok()?;

    let translation_key: Vec<u16> = r"\VarFileInfo\Translation"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut translation_ptr: *mut c_void = ptr::null_mut();
    let mut translation_len = 0u32;
    // SAFETY: buffer is the version-info block and both out pointers are live.
    let has_translation = unsafe {
        VerQueryValueW(
            buffer.as_ptr() as *const c_void,
            PCWSTR(translation_key.as_ptr()),
            &mut translation_ptr,
            &mut translation_len,
        )
    }
    .as_bool();
    if !has_translation
        || translation_ptr.is_null()
        || translation_len < 4
        || (translation_ptr as usize) < buffer.as_ptr() as usize
    {
        return None;
    }
    let offset = translation_ptr as usize - buffer.as_ptr() as usize;
    // Translation entries are DWORDs: low WORD = language id, high WORD = code page.
    if offset + 4 > buffer.len() {
        return None;
    }
    let language_id = u16::from_le_bytes([buffer[offset], buffer[offset + 1]]);
    let code_page = u16::from_le_bytes([buffer[offset + 2], buffer[offset + 3]]);
    let string_key = format!(r"\StringFileInfo\{language_id:04x}{code_page:04x}\{name}");
    query_version_string(&buffer, &string_key)
}

fn query_version_string(buffer: &[u8], key: &str) -> Option<String> {
    let wide: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let mut value_ptr: *mut c_void = ptr::null_mut();
    let mut value_len = 0u32;
    // SAFETY: buffer is the version-info block and both out pointers are live.
    let found = unsafe {
        VerQueryValueW(
            buffer.as_ptr() as *const c_void,
            PCWSTR(wide.as_ptr()),
            &mut value_ptr,
            &mut value_len,
        )
    }
    .as_bool();
    if !found || value_ptr.is_null() || value_len == 0 {
        return None;
    }
    let start = value_ptr as usize;
    let base = buffer.as_ptr() as usize;
    if start < base {
        return None;
    }
    let offset = start - base;
    let byte_len = (value_len as usize).checked_mul(2)?;
    if offset.checked_add(byte_len)? > buffer.len() {
        return None;
    }
    let mut units = Vec::with_capacity(value_len as usize);
    for index in 0..value_len as usize {
        let byte_index = offset + index * 2;
        units.push(u16::from_le_bytes([
            buffer[byte_index],
            buffer[byte_index + 1],
        ]));
    }
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    let text = String::from_utf16_lossy(&units[..end]);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Returns the simple display name (CN) of a file's Authenticode signer when
/// Windows trusts the embedded signature. Network revocation lookups are
/// disabled (`WTD_REVOCATION_CHECK_NONE`) and URL retrieval is cache-only
/// (`WTD_CACHE_ONLY_URL_RETRIEVAL`), so verification never waits on the
/// network — notably it cannot stall while the caller holds the session lock.
pub(crate) fn verified_file_publisher(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE(ptr::null_mut()),
        pgKnownSubject: ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info as *mut WINTRUST_FILE_INFO,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(
            WTD_REVOCATION_CHECK_NONE.0 | WTD_CACHE_ONLY_URL_RETRIEVAL.0,
        ),
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: action and data are live, correctly sized structs; file_info
    // points to a null-terminated wide path that outlives the call.
    let status = unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        )
    };
    let publisher = if status == 0 {
        extract_signer_publisher(&data)
    } else {
        None
    };
    // Release the provider state acquired by WTD_STATEACTION_VERIFY.
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: same live structs; this closes the state created above.
    unsafe {
        let _ = WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut c_void,
        );
    }
    publisher
}

fn extract_signer_publisher(data: &WINTRUST_DATA) -> Option<String> {
    if data.hWVTStateData.is_invalid() {
        return None;
    }
    // SAFETY: hWVTStateData came from a successful WinVerifyTrust verify call
    // and is still open until WTD_STATEACTION_CLOSE.
    let provider = unsafe { WTHelperProvDataFromStateData(data.hWVTStateData) };
    if provider.is_null() {
        return None;
    }
    // SAFETY: provider is a valid CRYPT_PROVIDER_DATA pointer from WinTrust.
    let signer = unsafe { WTHelperGetProvSignerFromChain(provider, 0, false, 0) };
    if signer.is_null() {
        return None;
    }
    // SAFETY: signer is a valid CRYPT_PROVIDER_SGNR pointer from WinTrust.
    let cert = unsafe { WTHelperGetProvCertFromChain(signer, 0) };
    if cert.is_null() {
        return None;
    }
    // SAFETY: cert is a valid CRYPT_PROVIDER_CERT pointer; pCert stays owned
    // by the provider state until it is closed after this function returns.
    let cert_context = unsafe { (*cert).pCert };
    if cert_context.is_null() {
        return None;
    }
    // SAFETY: cert_context is a valid CERT_CONTEXT pointer for the duration
    // of the provider state.
    cert_simple_name(unsafe { &*cert_context })
}

fn cert_simple_name(cert: &windows::Win32::Security::Cryptography::CERT_CONTEXT) -> Option<String> {
    // SAFETY: cert is a valid CERT_CONTEXT pointer for the call duration.
    let length = unsafe { CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None) };
    if length <= 1 {
        return None;
    }
    let mut buffer = vec![0u16; length as usize];
    // SAFETY: buffer has room for `length` UTF-16 units including the null.
    let copied = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut buffer),
        )
    };
    if copied <= 1 {
        return None;
    }
    let name = String::from_utf16_lossy(&buffer[..copied as usize - 1]);
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
