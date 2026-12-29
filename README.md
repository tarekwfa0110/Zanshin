# Zanshin

A Tauri desktop app for planning focus activities and blocking distracting apps and websites.

Built with [Tauri 2](https://tauri.app/) (Rust), React 19, TypeScript, Vite and Tailwind CSS.

## Prerequisites

- Windows 10/11
- Node.js 22.6+ (the recommender tests use `--experimental-strip-types`)
- Rust toolchain (stable) and Cargo
- Tauri system dependencies for your OS (see the [Tauri prerequisites guide](https://tauri.app/start/prerequisites/))

## Setup

This project uses **npm** (a `preinstall` guard blocks other package managers). Do not commit `bun.lock`, `pnpm-lock.yaml` or `yarn.lock`.

```sh
npm install
```

## Run

```sh
npm run tauri dev   # full desktop app (Vite frontend + Rust backend)
npm run dev         # frontend only in the browser
```

## Build

```sh
npm run build                                      # frontend type-check and production build
npm run tauri build -- --no-bundle                 # compile the desktop app without an installer
npm run tauri build                                # build the app, native host, and Windows installers
```

`npm run tauri build` produces both an NSIS setup executable (`bundle/nsis/Zanshin_<version>_x64-setup.exe`) and an MSI (`bundle/msi/Zanshin_<version>_x64_en-US.msi`) under `src-tauri/target/release/`. The installers include `Zanshin.exe`, `zanshin-native-host.exe`, the Chromium extension files under `extension/`, the Firefox variant under `extension-firefox/`, and host registration scripts under `scripts/`.

For development you can also build only the native host:

```sh
npm run build:native-host
```

## Tests and checks

Run the same core checks used by the Windows CI workflow:

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --all-targets
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run build
npm run test:extension
npm run test:recommender
```

Pull requests and pushes to `main` run these checks plus a Windows Tauri application build. See [Windows release checklist](docs/release-checklist.md) for the manual integration checks that CI cannot perform, and [Releasing Zanshin](docs/releasing.md) for updater signing, Windows Authenticode signing, update-feed publishing, and extension-store submission.

## App enforcement (Windows)

App enforcement uses Win32 process and window APIs directly from Rust (no PowerShell). Only visible windowed desktop applications are managed; background processes and UWP/Store apps hosted by `ApplicationFrameHost.exe` are not reliably attributable and are not closed. Processes are identified by PID plus creation time, so a recycled PID is never mistaken for the process that was classified. After the grace period, disallowed apps are terminated; confirmed closures are offered for reopening with their previous window placement restored where the app exposes one.

The `windows` crate is used instead of `sysinfo` because `sysinfo` truncates process start time to seconds (a weaker PID-reuse identity), requires a heavier image-path API, and provides no window-handle or Authenticode support.

## Browser website enforcement (Windows)

Website enforcement uses the **Zanshin Focus Guard** Manifest V3 extension and a small native messaging host. The extension uses the Declarative Net Request API; it does not read page contents or browsing history. It requests the `tabs` permission so it can report the titles, domains (URLs reduced to their origin), and favicons of currently open non-incognito tabs to the local desktop app for activity suggestions; this data stays on the device and is never uploaded. Chrome, Edge, Brave, Opera, and Arc (Chromium builds) and Firefox >= 113 (the `extension-firefox/` event-page variant) are supported. When an activity has allowed websites, Zanshin exempts only validly signed Google Chrome and Microsoft Edge executables from app closing; lookalike executables (and other browsers) remain subject to the allowed-app list. The exemption does not prove that website rules are active: Focus Guard must still be installed, connected, and applied to the browser profile in use.

### From an installed build

The NSIS installer places everything under `%LOCALAPPDATA%\Zanshin` (the MSI installs under `Program Files\Zanshin` by default):

1. In Chrome, open `chrome://extensions` (or `edge://extensions`, `brave://extensions`, `opera://extensions`, `arc://extensions`), enable Developer mode, and choose **Load unpacked**. Select the installed `extension` folder (for example `%LOCALAPPDATA%\Zanshin\extension`). Copy the extension ID shown by the browser.
2. Register the bundled host for the browser(s) you use:

   ```powershell
   & "$env:LOCALAPPDATA\Zanshin\scripts\install-native-host.ps1" -ExtensionId "your-32-character-extension-id"
   ```

   Pass one ID per Chromium browser/profile you loaded the extension into: `-ExtensionId @("chrome-id", "edge-id")`. The script locates the installed `zanshin-native-host.exe` automatically. For an MSI install, run the script from `C:\Program Files\Zanshin\scripts`.

   For Firefox, in `about:debugging#/runtime/this-firefox` choose **Load Temporary Add-on** and select the `manifest.json` in the installed `extension-firefox` folder (add-on ID `zanshin-focus-guard@zanshin.local`). Temporary add-ons are removed when Firefox restarts; re-load the folder or install a signed build after restarting. The install script (and the onboarding dialog's **Register Firefox host** button) always writes the Firefox native-host registration, with or without Chromium IDs.

3. Restart the browser. The extension popup should show **Connected · no active session** when Zanshin is not running a focus session.

### From a development checkout

1. Build the native host with `npm run build:native-host`.
2. Load the repository's `extension` folder as an unpacked extension and copy the extension ID.
3. Register the host with an explicit executable path:

   ```powershell
   .\scripts\install-native-host.ps1 -ExtensionId "your-32-character-extension-id" -HostExecutablePath ".\src-tauri\target\release\zanshin-native-host.exe"
   ```

4. Restart the browser.

The installer writes per-user native messaging registrations under HKCU for Chrome, Edge, Brave, Opera, Arc, and Firefox (Firefox uses a separate manifest with `allowed_extensions` instead of `allowed_origins`). It does not require administrator privileges. To remove the registrations, run `scripts/uninstall-native-host.ps1`. The Firefox variant is generated from `extension/` by `npm run build:firefox-extension`; `npm run test:extension` fails if the committed copy drifts.

During an active session, only the activity's allowed domains (and their subdomains) are permitted for every blocked resource type. An empty website list blocks regular HTTP and HTTPS websites. Browser-internal pages are outside extension network rules. Website rules are session-scoped in the browser and are cleared when the browser closes; on reconnect, the extension reads the persisted Zanshin session and restores the correct rules. The extension also persists the active deadline and clears its rules at expiry or on the next worker start even if the native host is unreachable.

The native host validates the calling extension ID against the locally registered IDs. It handles read-only `get_state` requests (returning only the active session ID, end time, and allowed website domains) and bounded `report_tabs` requests that it stores locally as open-tab suggestions for the activity editor. It does not expose activity names, allowed applications, or other app data. The host canonicalizes and bounds website entries before returning them, so sessions created by older builds are limited to plain domains and stay within the native message limit. The host re-checks the registered ID list on every request, so removing an extension ID or running the uninstaller stops an already-open host on its next poll.

## Activity pickers

The activity editor suggests allowed apps and websites with their icons while still accepting free-text entry. App suggestions come from running windowed processes, the Windows Uninstall registry keys and App Paths, and Start Menu shortcuts, deduplicated by executable name, grouped by source, and shown with friendly names (no `.exe` suffix) and icons extracted from the executables. Python tools, Windows SDK/Kits, Visual Studio/MSBuild, Node/Bun/Git runtimes, debugger executables, Windows system utilities, and installer/uninstaller helpers are hidden from suggestions, though they can still be entered manually. Website suggestions come from currently open tabs reported by the connected browser guard (active tab first, with favicons), domains already used by other activities, and optionally browser bookmarks. Websites without an open-tab icon get a favicon from the local Chromium favicon cache for domains already shown (no page URLs or history entries are exposed); nothing is uploaded. Bookmarks are read-only and only loaded after ticking the opt-in checkbox; Chrome, Edge, and Firefox bookmark files are read locally via a temporary SQLite copy for Firefox, and only domains and titles are shown. Nothing is uploaded.

## Session history and recommendations

Finished sessions are recorded in `session_history.json` inside the app data directory (start/end time, planned end, whether the session completed, and apps closed by enforcement). The home page ranks the top three activities with a transparent weighted score: time-of-day fit (Gaussian around the activity's typical time), fit with the time remaining today, recent history (recency, frequency, completion rate), and category variety. Each card shows the main reason for its ranking as a chip, and the activity that just finished is skipped unless it is the only one. Run `npm run test:recommender` to execute the scorer unit tests.

## Tray, notifications, and session controls

Zanshin stays in the system tray when its window is closed (choose **Quit Zanshin** from the tray menu to exit). The tray tooltip shows the remaining time or paused state, and the menu can show the window, pause or resume, and end the session. Closing the window only hides it; a single running instance is enforced so a second launch focuses the existing window. Optional launch at sign-in starts minimized to the tray (`--hidden`).

During a session you can pause (freezing remaining time and suspending app enforcement), take a 5-minute break that resumes automatically, or extend by 10 or 25 minutes. Ending a paused session is recorded as ended early, never completed. Keyboard shortcuts: `Alt+1`..`Alt+5` switch between Today, Activities, History, Settings, and Diagnostics; `Alt+P` pauses or resumes an active session.

Settings (stored in `settings.json` next to the other data files) control the grace period, extra protected apps, the browser carrier exemption, automatic reopening of apps closed during a session, each notification type, and autostart. The first launch shows a browser-guard onboarding dialog; it and the Diagnostics page report native-host and browser registration status, the last extension connection, enforcement health, and recent enforcement actions. The History page summarizes focus time, completion, and apps closed per activity. Windows notifications are sent from Rust so they also appear while the window is hidden in the tray.

## Updates

The Tauri updater plugin fetches the signed release manifest (`latest.json`) from the GitHub release feed configured in `src-tauri/tauri.conf.json` and verifies the installer signature against the bundled public key. Zanshin silently checks once at startup and notifies when a new version exists; installing is always a deliberate action from Settings → **Check for updates** (the app exits and restarts around the NSIS install). See [Releasing Zanshin](docs/releasing.md) for key management, artifact signing, and feed publishing.

## Data storage

Activities are stored in `activities.json`, finished sessions in `session_history.json`, settings in `settings.json`, and closed-app recovery entries in `closed_apps.json` inside the app data directory. Writes are atomic (temp file + rename), cross-process store/recovery locks serialize the monitor and windows, and activity input is validated on add/update. Delete is immediate; there is no undo.

## Recommended IDE setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
