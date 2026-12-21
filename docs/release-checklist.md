# Windows release checklist

This checklist is the manual complement to the Windows CI workflow. CI verifies compilation and automated tests; it cannot prove that Windows process enforcement or a real browser installation behaves correctly.

## Before a release

- [ ] Confirm the Windows CI workflow passes on the exact commit being released.
- [ ] Build the native messaging host and desktop app using the commands in the README.
- [ ] Build the distributable Windows installer with `npm run tauri build`.
- [ ] Install the app on a clean Windows user account and confirm it starts.
- [ ] Confirm existing activities survive an app upgrade and a normal restart.
- [ ] Confirm an active session is restored after closing and reopening Zanshin.

## Desktop session and application enforcement

- [ ] Start a session with an allowed application already open; confirm it remains open.
- [ ] Start a session with a disallowed application already open; confirm it receives a graceful close request first.
- [ ] Verify a disallowed application that ignores the close request is handled after the 30-second grace period.
- [ ] Confirm Zanshin, Explorer, Task Manager, and Windows system processes are not terminated.
- [ ] Open a disallowed application during a session; confirm enforcement catches it.
- [ ] Confirm enforcement stops when a session ends or expires.
- [ ] Test confirmed early exit and emergency exit separately.
- [ ] Test an activity with an empty allowed-app list.

## Browser extension and native host

- [ ] Load the unpacked `extension` directory in Chrome or Edge.
- [ ] Register the native host with that browser's exact extension ID using `scripts/install-native-host.ps1`.
- [ ] Confirm the extension reports a healthy connection while Zanshin is running.
- [ ] Confirm allowed domains and their subdomains load during a session.
- [ ] Confirm a non-allowlisted HTTP and HTTPS destination is blocked, including subresources.
- [ ] Test an empty website allowlist.
- [ ] Confirm rules clear after normal session end and expiry.
- [ ] Restart the browser during an active session; confirm rules are restored.
- [ ] Restart Zanshin during an active session; confirm the extension reconnects and reads the same session.
- [ ] While a session is active and the browser stays open, stop the native messaging host process (`zanshin-native-host.exe`, e.g. via Task Manager); confirm the extension reports the disconnect, then reconnects on its own and restores the same session's website rules without reopening the browser.
- [ ] Uninstall the native host and confirm the extension reports the disconnected state.
- [ ] Confirm browser-internal pages remain accessible and understand that they are outside website enforcement.

## Distribution limitations

The current project does not configure code signing, automatic updates, or a hosted extension-store listing. Unsigned Windows installers may display security warnings. Do not describe a build as a public production release until signing, update delivery, and the manual checks above have been addressed.
