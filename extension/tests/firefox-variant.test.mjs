import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

test("the committed Firefox extension matches the shared source", () => {
  const result = spawnSync(
    process.execPath,
    [path.join(repoRoot, "scripts", "build-firefox-extension.mjs"), "--check"],
    { cwd: repoRoot, encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr || result.stdout);
});

test("the Firefox manifest uses an event page with a fixed add-on ID", () => {
  const manifest = JSON.parse(
    readFileSync(path.join(repoRoot, "extension-firefox", "manifest.json"), "utf8"),
  );
  assert.equal(manifest.manifest_version, 3);
  assert.deepEqual(manifest.background.scripts, ["service-worker.js"]);
  assert.equal(manifest.background.type, "module");
  assert.equal(manifest.background.service_worker, undefined);
  assert.equal(manifest.minimum_chrome_version, undefined);
  assert.equal(manifest.browser_specific_settings.gecko.id, "zanshin-focus-guard@zanshin.local");
  assert.equal(manifest.browser_specific_settings.gecko.strict_min_version, "113.0");
  for (const permission of ["nativeMessaging", "declarativeNetRequest", "storage", "alarms", "tabs"]) {
    assert.ok(manifest.permissions.includes(permission), permission);
  }
  assert.equal(manifest.permissions.includes("favicon"), false);
});
