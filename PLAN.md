# Zanshin product plan

Goal: take Zanshin from a working prototype to a real-life desktop application.
Ordered by user impact; each phase is shippable on its own.

## Current state (verified in code)

- App enforcement calls Win32 APIs directly from Rust (`src-tauri/src/win32.rs`):
  a ToolHelp process snapshot + `EnumWindows` scan, `GetProcessTimes`
  creation-time identity, `PostMessageW(WM_CLOSE)` close requests,
  `TerminateProcess` after the grace period, and window placement
  capture/restore on relaunch. The `EnforcementRunner` trait keeps the loop
  logic and session re-validation in Rust; there is no PowerShell, base64
  transport, or script-size limit. Browser trust is checked with Authenticode
  (`WinVerifyTrust` + signer CN).
- Recommendations use the weighted scorer in `src/recommender.ts`
  (time fit, now-fit, history, variety) fed by persisted session history
  (`src-tauri/src/history.rs`); top 3 shown with a reason chip.
- Allowed apps/websites use candidate picker comboboxes with free-text
  fallback (`src/CandidatePicker.tsx`, `src-tauri/src/discovery.rs`).
- Chrome/Edge are exempt from app closing while an activity has allowed
  websites (Phase 0.1); the exemption depends only on that nonempty list,
  not on Focus Guard being connected, so an unprotected browser profile
  can stay open without destination restrictions.
- Apps closed by enforcement are recorded and offered for reopening
  (Reopen/Dismiss) after the session ends (Phase 0.2).
- Website blocking covers Chrome, Edge, Brave, Opera, Arc, and Firefox
  >=113 (committed `extension-firefox/` event-page variant).
- Tray icon, notifications, autostart, pause/break/extend, settings page,
  onboarding, updater, and a real CSP are all implemented (Phases 4-5).

---

## Phase 0 — Maturity quick wins (do first, small, high impact)

### 0.1 Browser-as-carrier exemption — ✅ implemented
During an active session, exempt only validly signed Google Chrome
and Microsoft Edge executables from app closing whenever the activity
has a nonempty allowed-website list. The exemption depends on that list
only — not on Focus Guard connectivity — so a browser profile without
the extension, with a disconnected host, or without rules for the
current session stays open without destination restrictions. Website
blocking applies only after Focus Guard is installed, connected, and
has applied the current session in that profile/browser. Executables
that merely use a Chrome/Edge process name but lack the expected valid
publisher signature remain subject to the allowed-app list. Firefox
and other unsupported browsers are not exempt and remain subject to
the allowed-app list.

### 0.2 Reopen closed apps after the session — ✅ implemented
When enforcement closes a disallowed app, it records
`{ name, exe path, window title }` — but only after the identified
process exit is confirmed, not when the close request is delivered.
The monitor merges confirmed records into a retained, persisted batch
(`closed_apps.json`, batch-id checked by the UI commands); on session
end/expiry the UI offers Reopen/Dismiss for that exact batch and
relaunches via `Command::spawn`. Apps that fail to relaunch stay listed
for retry. Future work: window placement capture/restore (Phase 1),
per-app selection checkboxes, and relaunch via `ShellExecuteW` (see
1.2). Caveat to communicate in UI/docs: this restarts the app fresh;
document recovery is the app's own responsibility.

### 0.3 Warn before closing — ✅ implemented (grace shortened to 5s)
Grace period shortened from 30s to 5s (`CLOSE_GRACE_SECS`). Note the
distinction: enforcement sends the initial graceful close request
(`CloseMainWindow()`/`WM_CLOSE`) immediately and only then creates the
pending entry; the five-second grace runs from that request until
force termination, not until the request itself. Each successful close
request publishes its pending deadline immediately (absolute
`expires_at`, so the frontend countdown stays accurate between polls),
and the session view warns throughout ("X will close in Ns — save your
work now"). Tray notification and "Allow this app"/"Close now" actions
come with Phase 4.

### 0.4 Open allowed site from Zanshin — ✅ implemented
Allowed-website chips in the prep and activity-detail dialogs are now
buttons that open the site in the default browser (opener plugin).
Works during a session because of 0.1.

## Phase 1 — Replace PowerShell enforcement with Win32 APIs (Rust `windows` crate) — [x] implemented

Replace every script in `session.rs` with direct Win32 calls from the
existing enforcement loop. Keep the runner trait shape
(renamed to `EnforcementRunner`) so loop logic/grace handling is untouched;
`scan_script`, base64 transport, `SESSION_GUARD`, the `Add-Type` snippet,
and the 28,000-char transport limit are deleted.

| Need today (PowerShell) | Win32 API |
|---|---|
| `Get-Process` scan (visible apps) | `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` + `Process32FirstW/NextW` for pid/name; `EnumWindows` + `GetWindowThreadProcessId` + `IsWindowVisible` to keep only windowed processes |
| exe name / full path | `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` |
| `StartTime.ToFileTimeUtc()` identity check | `GetProcessTimes` → creation `FILETIME` (same tick identity, PID-reuse safe) |
| `CloseMainWindow()` | `PostMessageW(hwnd, WM_CLOSE)` |
| Inline C# `RequestClose` fallback | Same logic natively: `EnumWindows`, prefer first visible+enabled window of the pid, else first visible |
| `Stop-Process -Force` after grace | `TerminateProcess` |
| Session re-validation before acting (`SESSION_GUARD`) | Keep in Rust: re-read `active_session.json` and compare `session_id` + `ends_at` before posting/killing |
| (new, for 0.2) window placement | `GetWindowPlacement` / `GetWindowRect`, `IsIconic/IsZoomed`, `MonitorFromWindow`, `GetMonitorInfoW` |

Notes: prefer the `windows` crate (safe wrappers) over raw `windows-sys`
where possible; all `unsafe` blocks get a `// SAFETY:` comment. UWP/Store
apps whose image name is `ApplicationFrameHost.exe` are a known limitation
— documented in the README; activation via `IApplicationActivationManager`
is a later enhancement. Expected wins: no console flashes, no 15s PowerShell
timeouts, faster scans (timer-friendly), no script-size limits, works if
PowerShell is restricted by policy.

Decision: the `sysinfo` crate was evaluated and not adopted for Phase 1.
On Windows it resolves image paths via `GetModuleFileNameExW` (needs more
access than `PROCESS_QUERY_LIMITED_INFORMATION` + `QueryFullProcessImageNameW`),
exposes process start time only in whole seconds (weaker PID-reuse identity
than `GetProcessTimes` FILETIME ticks), and offers no window-handle or
Authenticode APIs. The `windows` crate is used directly for the needed
Win32 surface.

## Phase 2 — Pickers instead of typing (apps & websites dropdowns) — [x] implemented

New backend commands feeding combobox/multi-select UI in the activity form;
free-text entry remains as fallback. Discovery lives in
`src-tauri/src/discovery.rs` and runs off the async runtime via
`spawn_blocking`; the UI is `src/CandidatePicker.tsx` used by
`src/FormModal.tsx`.

### Apps (`get_app_candidates`)
Merge, dedupe by exe name, grouped in the UI:
1. **Running apps** — reuse Phase 1 enumeration (`QueryFullProcessImageNameW`).
2. **Installed apps** — Uninstall registry keys
   (`HKLM\...\Uninstall`, `HKLM\...\WOW6432Node\...\Uninstall`,
   `HKCU\...\Uninstall`: DisplayName/DisplayIcon/InstallLocation) via
   `RegOpenKeyExW/RegEnumKeyExW/RegQueryValueExW`, plus App Paths
   (`HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths`) for
   name→exe mapping.
3. **Start Menu shortcuts** — `SHGetKnownFolderPath(FOLDERID_Programs)`
   (+ Common Programs), resolve `.lnk` via `IShellLink`/`IPersistFile`.
Display names are upgraded from running/installed metadata while the primary
source group follows Running > Installed > Shortcut; protected processes are
filtered out so the picker never suggests something enforcement cannot close.
Developer tooling (Python tools, Windows SDK/Kits, Visual Studio/MSBuild,
Node/Bun/Git runtimes, debuggers), Windows system utilities, and
installer/uninstaller helpers are hidden from suggestions; display names drop
`.exe` suffixes and broken/non-executable shortcut targets are skipped.
App icons are extracted from each executable with `SHGetFileInfoW`, converted
to 32-bit RGBA, PNG-encoded, cached in memory, and returned as data URLs.
Later: Store apps via `Windows.Management.Deployment.PackageManager` (WinRT)
if needed.

### Websites (`get_website_candidates`)
1. Currently open tabs reported by the connected browser extension through the
   native host (active tab of the focused window first, incognito skipped).
   The extension sends bounded local reports (`report_tabs`) with the URL
   origin (no path/query), title, and icon; the native host writes them
   atomically per extension/process and the app accepts only fresh reports
   (2 minutes).
2. Domains already used in other activities (canonicalized).
3. Browser bookmarks, read-only and opt-in: Chrome/Edge `Bookmarks` JSON
   under the user-data dir; Firefox `places.sqlite` (copy-then-read,
   `moz_places` domains only, via bundled SQLite).
Chromium icons use the local `_favicon` cache returned as data URLs (with a
per-icon timeout and origin fallback); Firefox icons use the data URIs exposed
by `tab.favIconUrl`. Websites without an open-tab icon fall back to a local
Chromium `Favicons` cache lookup for the domains already shown (copy-then-read,
no page URLs exposed), then a letter badge. The desktop app never fetches
remote favicons. The
static suggested-site list was removed. Bookmarks are only read after the user ticks the opt-in checkbox;
the picker groups suggestions by source (Open tabs > Used in your activities >
Browser bookmarks) with icons and supports search and free-text entry.
Never read browsing history silently; manual domain entry and existing
validation stay.

## Phase 3 — Recommendation algorithm v1 + session history - [x] implemented

Prerequisite: persist session history (activity, start/end, completed or
ended early, started-app violations) — needed for any learning and for
stats in Phase 4.

Replace `scoreActivity` with a transparent, weighted, unit-tested scorer:
- **Time fit** — Gaussian falloff around `typical_time` instead of linear.
- **Now-fit** — duration vs. time left today / user-set available window.
- **History** — recency (not done recently), frequency, completion rate.
- **Variety** — penalize the category done most recently.
- **Explainability** — surface the top reason as a chip
  ("Usual at this time", "Not done in 3 days", "Short session").
Outputs: ranked top 3, deterministic tie-breaks, no repeat of the
just-finished activity. Tune weights later from history once data exists.

Implemented: finished sessions (completed or ended early) are persisted to
`session_history.json` by `src-tauri/src/history.rs` (capped at 2000 entries,
violations merged by process identity during teardown) and exposed through
`get_session_history`. The scorer lives in `src/recommender.ts` (weights:
0.45 time, 0.20 now-fit, 0.25 history, 0.10 variety; Gaussian sigma 90
minutes), renders its top reason as a chip on the featured cards, and is
covered by `npm run test:recommender` (Node test runner).

## Phase 4 — Real-life polish — [x] implemented

- **Tray icon** (`tauri::tray`): tooltip shows remaining time or paused
  state, menu has Show / Pause-Resume / End / Quit, left click shows the
  window, closing the window hides to tray unless Quit was chosen, and
  `--hidden` starts minimized (used by autostart).
- **Notifications** (`tauri-plugin-notification`): session start, 5-min
  warning, expiry, and blocked-app attempts, each toggleable. Notifications
  are sent from Rust so they also fire while hidden in the tray.
- **Autostart** (`tauri-plugin-autostart`, opt-in) + **single-instance**
  (second launch focuses the window) + **window-state** plugins.
- **Session controls**: pause (freezes remaining time and suspends
  enforcement), 5-min break with auto-resume, extend (+10/+25 min), and
  keyboard shortcuts (`Alt+1..5` pages, `Alt+P` pause/resume).
- **Settings page** (`src/SettingsPage.tsx`, `src-tauri/src/settings.rs`):
  grace period (0-60s, captured per close request so in-flight countdowns
  do not move), extra protected apps, browser exemption toggle, restore
  closed apps automatically, notification toggles, launch at sign-in, and
  a link to browser-guard setup.
- **Onboarding wizard** (`src/OnboardingDialog.tsx`): shows first launch
  setup steps, detects native host / manifest / extension connection
  through `get_integration_status`, and can register a Chromium extension
  ID directly from the app (`register_native_host`).
- **Diagnostics view** (`src/DiagnosticsPage.tsx`): enforcement health,
  pending closures, native-host and per-browser registration status,
  last extension connection, and recent enforcement actions.
- **History & stats** (`src/StatsPage.tsx`): focus time, completed vs.
  ended-early sessions, apps closed per activity, and recent sessions.
- Hygiene: real CSP (including `ipc: http://ipc.localhost` and Google
  Fonts origins, with a dev CSP for Vite HMR), consistent empty/error
  states, keyboard shortcuts, and verified UTF-8 sources.

## Phase 5 — Browser coverage + distribution

### 5.1 Browsers beyond Chrome/Edge — implemented
- **Firefox** (>=113): the shared extension source runs in both Chromium and
  Firefox — the background/popup code selects `globalThis.browser ??
  globalThis.chrome` and uses a promise-aware `alarms.clear`. A committed
  `extension-firefox/` variant (generated by
  `scripts/build-firefox-extension.mjs`, drift-checked by
  `npm run test:extension`) uses an event-page background
  (`background.scripts` + `type: "module"`) and
  `browser_specific_settings.gecko` with the fixed add-on ID
  `zanshin-focus-guard@zanshin.local`. Registration differs: the Firefox
  host manifest uses `allowed_extensions` (add-on ID) instead of
  `allowed_origins`, written to `com.tarek.zanshin.firefox.json` and
  registered under `HKCU\Software\Mozilla\NativeMessagingHosts`. The native
  host distinguishes Firefox (argv1 = manifest path, argv2 = add-on ID) from
  Chromium (argv1 = `chrome-extension://<id>/`) and validates the caller
  against `allowed-extension-ids.txt` either way. The Chromium manifest
  pins a `key`, giving every unpacked load the stable ID
  `ieebkimalkobjnkhagllclndigjcohcj`; the app registers that ID (plus
  Firefox) itself at startup, so users never copy an extension ID or run
  the install script.
- **Brave/Opera/Arc (Chromium forks)**: their `NativeMessagingHosts` keys
  (`BraveSoftware\Brave-Browser`, `Opera Software\Opera Stable`,
  `ArcBrowser\Arc`) are registered by the install script and by the app's
  `register_native_host` — same extension, same host. The browser-carrier
  exemption (signed executable + allowed websites) still covers only
  Chrome/Edge.
- Safari: out of scope (needs macOS + signed app).
- Manual matrix on real browsers (Chrome, Edge, Brave, Opera, Arc, Firefox)
  remains in `docs/release-checklist.md`.

### 5.2 Shipping (already tracked in `todo.md`) — wired up, keys/certs pending
- `tauri-plugin-updater` is integrated: Rust + JS deps, `updater:default`
  capability, `plugins.updater.pubkey`/`endpoints` in `tauri.conf.json`, a
  silent update check at startup that notifies when a new version exists,
  and a Settings → **Check for updates** flow (check → download/install).
  Updater artifacts are produced only by the
  release-only `src-tauri/tauri.updater.conf.json`
  (`npm run tauri:build:release`, requires `TAURI_SIGNING_PRIVATE_KEY*`) so
  local/CI builds without keys keep working.
- Windows Authenticode config (thumbprint/`signCommand`, `docs/releasing.md`
  §4) and the extension-store submission steps (`docs/releasing.md` §5) are
  documented but need the maintainer's certificate and store accounts; until
  then installers are unsigned and extensions load unpacked/temporary.
  See `docs/releasing.md` for the full runbook (updater keypair, `.sig`
  artifacts, `latest.json` feed, signing, store submissions).

---

## Sequencing & dependencies

0 (browser carrier, reopen, warn) → 1 (no more PowerShell) →
2 (pickers, reuses 1's enumeration) → 3 (history then recommender) →
4 (tray/notifications/settings) → 5 (Firefox/forks, signing, updater).

## Risks & open questions

- AV/EDR heuristics may flag `TerminateProcess` loops; mitigated by code
  signing (5.2) and by preferring graceful `WM_CLOSE`.
- UWP/Store apps share `ApplicationFrameHost.exe` — per-app restore may
  be inaccurate; document and handle gracefully.
- Reading browser bookmarks touches user data: opt-in only, domains
  extracted locally, never uploaded (app stays fully offline).
- `windows` crate feature surface is large; enable only needed features
  to control compile time/size.
