# Zanshin

A Tauri desktop app for planning focus activities and blocking distracting apps and websites.

Built with [Tauri 2](https://tauri.app/) (Rust), React 19, TypeScript, Vite and Tailwind CSS.

## Prerequisites

- Windows 10/11
- Node.js 22+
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

`npm run tauri build` produces both an NSIS setup executable (`bundle/nsis/Zanshin_<version>_x64-setup.exe`) and an MSI (`bundle/msi/Zanshin_<version>_x64_en-US.msi`) under `src-tauri/target/release/`. The installers include `Zanshin.exe`, `zanshin-native-host.exe`, the browser extension files under `extension/`, and host registration scripts under `scripts/`.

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
```

Pull requests and pushes to `main` run these checks plus a Windows Tauri application build. See [Windows release checklist](docs/release-checklist.md) for the manual integration checks that CI cannot perform.

## App enforcement (Windows)

App enforcement uses Win32 process and window APIs directly from Rust (no PowerShell). Only visible windowed desktop applications are managed; background processes and UWP/Store apps hosted by `ApplicationFrameHost.exe` are not reliably attributable and are not closed. Processes are identified by PID plus creation time, so a recycled PID is never mistaken for the process that was classified. After the grace period, disallowed apps are terminated; confirmed closures are offered for reopening with their previous window placement restored where the app exposes one.

The `windows` crate is used instead of `sysinfo` because `sysinfo` truncates process start time to seconds (a weaker PID-reuse identity), requires a heavier image-path API, and provides no window-handle or Authenticode support.

## Browser website enforcement (Windows)

Website enforcement uses the **Zanshin Focus Guard** Manifest V3 extension and a small native messaging host. The extension uses Chromium's Declarative Net Request API; it does not read page contents or browsing history. Chrome and Microsoft Edge are supported. When an activity has allowed websites, Zanshin exempts only validly signed Google Chrome and Microsoft Edge executables from app closing; lookalike executables remain subject to the allowed-app list. The exemption does not prove that website rules are active: Focus Guard must still be installed, connected, and applied to the browser profile in use.

### From an installed build

The NSIS installer places everything under `%LOCALAPPDATA%\Zanshin` (the MSI installs under `Program Files\Zanshin` by default):

1. In Chrome, open `chrome://extensions` (or `edge://extensions`), enable Developer mode, and choose **Load unpacked**. Select the installed `extension` folder (for example `%LOCALAPPDATA%\Zanshin\extension`). Copy the extension ID shown by the browser.
2. Register the bundled host for the browser(s) you use:

   ```powershell
   & "$env:LOCALAPPDATA\Zanshin\scripts\install-native-host.ps1" -ExtensionId "your-32-character-extension-id"
   ```

   If you use both browsers, pass both IDs: `-ExtensionId @("chrome-id", "edge-id")`. The script locates the installed `zanshin-native-host.exe` automatically. For an MSI install, run the script from `C:\Program Files\Zanshin\scripts`.

3. Restart the browser. The extension popup should show **Connected · no active session** when Zanshin is not running a focus session.

### From a development checkout

1. Build the native host with `npm run build:native-host`.
2. Load the repository's `extension` folder as an unpacked extension and copy the extension ID.
3. Register the host with an explicit executable path:

   ```powershell
   .\scripts\install-native-host.ps1 -ExtensionId "your-32-character-extension-id" -HostExecutablePath ".\src-tauri\target\release\zanshin-native-host.exe"
   ```

4. Restart the browser.

The installer writes a per-user native messaging registration under HKCU for Chrome and Edge. It does not require administrator privileges. To remove the registration, run `scripts/uninstall-native-host.ps1`.

During an active session, only the activity's allowed domains (and their subdomains) are permitted for every blocked resource type. An empty website list blocks regular HTTP and HTTPS websites. Browser-internal pages are outside extension network rules. Website rules are session-scoped in the browser and are cleared when the browser closes; on reconnect, the extension reads the persisted Zanshin session and restores the correct rules. The extension also persists the active deadline and clears its rules at expiry or on the next worker start even if the native host is unreachable.

The native host accepts only a read-only `get_state` request, validates the calling extension ID against the locally registered IDs, and returns only the active session ID, end time, and allowed website domains. It does not expose activity names, allowed applications, or other app data. The host canonicalizes and bounds website entries before returning them, so sessions created by older builds are limited to plain domains and stay within the native message limit. The host re-checks the registered ID list on every request, so removing an extension ID or running the uninstaller stops an already-open host on its next poll.

## Activity pickers

The activity editor suggests allowed apps and websites while still accepting free-text entry. App suggestions come from running windowed processes, the Windows Uninstall registry keys and App Paths, and Start Menu shortcuts, deduplicated by executable name and grouped by source. Website suggestions come from domains already used by activities, a small bundled list of study/work sites, and optionally browser bookmarks. Bookmarks are read-only and only loaded after ticking the opt-in checkbox; Chrome, Edge, and Firefox bookmark files are read locally via a temporary SQLite copy for Firefox, and only domains and titles are shown. Nothing is uploaded.

## Data storage

Activities are stored in `activities.json` inside the app data directory. Writes are atomic (temp file + rename) and validated on add/update. Delete is immediate; there is no undo.

## Recommended IDE setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
