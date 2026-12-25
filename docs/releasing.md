# Releasing Zanshin

Two independent signing systems are involved in a public release. Do not
confuse them:

| System | Signs | Key / certificate | Configured in |
| --- | --- | --- | --- |
| Tauri updater | The Windows installers (`.exe.sig` / `.msi.sig`) | Minisign keypair from `tauri signer generate` | `plugins.updater.pubkey` + `endpoints` in `src-tauri/tauri.conf.json`; private key via env vars at build time |
| Windows Authenticode | `Zanshin.exe`, the native host, and the installers | Code-signing certificate in the Windows certificate store | `bundle.windows.*` in a release config — not set in the base config |

The updater key is **not** a Windows certificate, and a Windows certificate
does **not** sign updater artifacts. A release that uses auto-updates needs
both.

## 1. Tauri updater keypair

The public key committed in `src-tauri/tauri.conf.json` belongs to the keypair
generated for this project. The matching private key must be kept outside the
repo (backup it securely — losing it means existing installs can never be
updated again, because they only trust the committed public key). Keep it in
a secrets manager or an encrypted backup, e.g. `~/.tauri/zanshin.key`.

If you need a fresh keypair (a new project, or a compromised/lost key — note a
new keypair only helps installs that already trust the new public key):

```sh
npm run tauri signer generate -- -w ~/.tauri/zanshin.key
```

Paste the contents of `~/.tauri/zanshin.key.pub` (one line) into
`plugins.updater.pubkey` in `src-tauri/tauri.conf.json`.

## 2. Build a release with updater artifacts

Updater artifacts are enabled only by `src-tauri/tauri.updater.conf.json`
(`bundle.createUpdaterArtifacts: true`), so normal local/CI builds do not
fail when no signing key is present:

```powershell
# tauri build reads TAURI_SIGNING_PRIVATE_KEY (a file path or the key
# contents); TAURI_SIGNING_PRIVATE_KEY_PATH alone is NOT honored by build.
$env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.tauri\zanshin.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""   # only if the key has a password
npm run tauri:build:release
```

This produces, under `src-tauri/target/release/bundle/`, the normal NSIS/MSI
installers plus a `.sig` file for each:

- `nsis/Zanshin_<version>_x64-setup.exe` + `.sig`
- `msi/Zanshin_<version>_x64_en-US.msi` + `.sig`

`TAURI_SIGNING_PRIVATE_KEY` accepts either the key file path or its contents.
(Verified locally: with only `TAURI_SIGNING_PRIVATE_KEY_PATH` set, bundling
succeeds but signing fails with "no private key".)

## 3. Publish the update feed

The app checks the endpoint(s) in `plugins.updater.pubkey`'s sibling key,
`plugins.updater.endpoints`, currently:

```
https://github.com/tarekwfa0110/Zanshin/releases/latest/download/latest.json
```

For each release, publish a `latest.json` next to the installers on the
GitHub release. Use the **NSIS** installer as the Windows update artifact
(Tauri resolves the `windows-x86_64` platform key; on Windows the updater
runs the NSIS installer):

```json
{
  "version": "0.2.0",
  "notes": "What changed in this release.",
  "pub_date": "2026-01-15T12:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "signature": "<contents of Zanshin_<version>_x64-setup.exe.sig>",
      "url": "https://github.com/tarekwfa0110/Zanshin/releases/download/v0.2.0/Zanshin_0.2.0_x64-setup.exe"
    }
  }
}
```

- `version` must be greater than the running app's version or `check()`
  returns `null`.
- `signature` is the inline contents of the `.sig` file — never a path/URL.
- `pub_date` must be RFC 3339 when present.
- Validate the whole file before publishing: Tauri validates every platform
  entry, so a malformed entry breaks updates for everyone.

The app silently checks this feed once at startup and notifies when a new
version is available; downloading/installing happens from
**Settings → Check for updates**.

## 4. Windows Authenticode signing (code signing)

Without this, Windows SmartScreen shows an "unknown publisher" warning and
some antivirus heuristics fire on the process-termination code.

Obtain a code-signing certificate (OV or EV; EV gets SmartScreen reputation
immediately) and install it in the `CurrentUser\My` (or `LocalMachine\My`)
certificate store. Then create a release-only config (do not commit the
thumbprint of a personal cert is fine to commit, but the cert itself never
goes in the repo), e.g. `src-tauri/tauri.signing.conf.json`:

```json
{
  "bundle": {
    "createUpdaterArtifacts": true,
    "windows": {
      "certificateThumbprint": "<SHA1 thumbprint of the cert, no spaces>",
      "digestAlgorithm": "sha256",
      "timestampUrl": "http://timestamp.digicert.com",
      "tsp": false
    }
  }
}
```

Build with `npm run tauri build -- --config src-tauri/tauri.signing.conf.json`
(and the updater env vars from §2 if the build should also emit `.sig`
files). If the certificate lives on a hardware token/cloud signing service
that `signtool` cannot reach directly, use a custom signing command instead:

```json
{
  "bundle": {
    "windows": {
      "signCommand": { "cmd": "my-signing-tool.exe", "args": ["sign", "%1"] }
    }
  }
}
```

Verify with `signtool verify /pa /v <file>`.

## 5. Extension stores (optional, removes Developer-mode installs)

| Browser | Submission |
| --- | --- |
| Chrome Web Store | `extension/` (Chromium build), Developer Dashboard → New item → upload zip |
| Edge Add-ons | Same zip as Chrome (Edge accepts the Chrome package) |
| Firefox AMO | `extension-firefox/` zip; add-on ID `zanshin-focus-guard@zanshin.local` is fixed in its manifest — the signed `.xpi` keeps that ID, which is what the native host's Firefox manifest `allowed_extensions` authorizes |

Until the extension is store-listed, users load it unpacked (Chromium) or as
a temporary add-on (Firefox, lost on restart) per the README setup steps. A
store build gets a browser-assigned Chromium extension ID, so users must
re-register the native host with the new ID after switching from an unpacked
install.

## 6. Release checklist

1. Bump `version` in `src-tauri/tauri.conf.json` (and `package.json`).
2. Run all checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test`, `npm run build`, `npm run test:extension`,
   `npm run test:recommender`.
3. Work through [docs/release-checklist.md](release-checklist.md).
4. Build with updater artifacts (§2) and Authenticode (§4).
5. Create the GitHub release with the installers, `.sig` files, and
   `latest.json` (§3).
6. Smoke-test: install the previous version, open Settings →
   **Check for updates**, confirm the new version installs and the app
   restarts.
