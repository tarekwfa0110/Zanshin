# Windows release checklist

This checklist is the manual complement to the Windows CI workflow. CI verifies compilation and automated tests; it cannot prove that Windows process enforcement or a real browser installation behaves correctly.

## Before a release

- [ ] Confirm the Windows CI workflow passes on the exact commit being released.
- [ ] Build the distributable Windows installers with `npm run tauri build` and confirm both the NSIS setup executable and the MSI are produced.
- [ ] Install the app on a clean Windows user account and confirm it starts as `Zanshin.exe`.
- [ ] Confirm the install directory contains `zanshin-native-host.exe`, `extension\`, and `scripts\`.
- [ ] Confirm existing activities survive an app upgrade and a normal restart.
- [ ] Confirm an active session is restored after closing and reopening Zanshin.

## Desktop session and application enforcement

- [ ] Start a session with an allowed application already open; confirm it remains open.
- [ ] Start a session with a disallowed application already open; confirm it receives a graceful close request first.
- [ ] Verify a disallowed application that ignores the close request is handled after the 10-second grace period, with a warning in the last 5 seconds.
- [ ] Confirm Zanshin, Explorer, Task Manager, and Windows system processes are not terminated.
- [ ] Open a disallowed application during a session; confirm enforcement catches it.
- [ ] Confirm enforcement stops when a session ends or expires.
- [ ] Test confirmed early exit and emergency exit separately.
- [ ] Test an activity with an empty allowed-app list.

## Browser extension and native host

- [ ] Load the unpacked `extension` directory from the installed app folder in Chrome or Edge.
- [ ] Register the bundled native host with that browser's exact extension ID using the installed `scripts\install-native-host.ps1` (without `-HostExecutablePath`).
- [ ] Confirm the extension reports a healthy connection while Zanshin is running.
- [ ] Confirm allowed domains and their subdomains load during a session.
- [ ] Confirm a non-allowlisted HTTP and HTTPS destination is blocked, including subresources.
- [ ] Test an empty website allowlist.
- [ ] Confirm rules clear after normal session end and expiry.
- [ ] Restart the browser during an active session; confirm rules are restored.
- [ ] Restart Zanshin during an active session; confirm the extension reconnects and reads the same session.
- [ ] While a session is active and the browser stays open, stop the native messaging host process (`zanshin-native-host.exe`, e.g. via Task Manager); confirm the extension reports the disconnect, then reconnects on its own and restores the same session's website rules without reopening the browser.
- [ ] Uninstall the native host with `scripts\uninstall-native-host.ps1` and confirm the extension reports the disconnected state.
- [ ] Confirm browser-internal pages remain accessible and understand that they are outside website enforcement.
- [ ] Uninstall Zanshin and confirm the app, bundled host, extension files, and scripts are removed (user app data is kept unless removal is chosen).

## Distribution limitations

The installers bundle the native host, extension files, and registration scripts, but the project does not configure code signing, automatic updates, or a hosted extension-store listing. Unsigned Windows installers may display security warnings. Do not describe a build as a public production release until signing, update delivery, and the manual checks above have been addressed.
