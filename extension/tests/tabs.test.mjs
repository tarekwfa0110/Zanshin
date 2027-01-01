import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  MAX_REPORTED_TABS,
  selectOpenTabs,
  tabReportUrl,
  trimReportedTabs,
} from "../tabs.js";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

test("selects only open http(s) non-incognito tabs with the focused active tab first", () => {
  const tabs = [
    { url: "chrome://settings", title: "Settings", active: false, windowId: 1 },
    { url: "https://inactive.example/a", title: " Inactive ", active: false, windowId: 1 },
    {
      url: "https://private.example/secret",
      title: "Private",
      active: true,
      windowId: 1,
      incognito: true,
    },
    { url: "https://other.example/b", title: "Other window tab", active: true, windowId: 2 },
    { url: "https://active.example/c", title: "Active tab", active: true, windowId: 1 },
    { url: "not a url", title: "Bad", active: false, windowId: 1 },
  ];
  const selected = selectOpenTabs(tabs, 1);
  assert.deepEqual(
    selected.map(({ url, title, active }) => ({ url, title, active })),
    [
      { url: "https://active.example/c", title: "Active tab", active: true },
      { url: "https://other.example/b", title: "Other window tab", active: false },
      { url: "https://inactive.example/a", title: "Inactive", active: false },
    ],
  );
});

test("reports only the origin of http(s) URLs", () => {
  assert.equal(tabReportUrl("https://example.com/private/path?token=secret#part"), "https://example.com");
  assert.equal(tabReportUrl("http://localhost:3000/page"), "http://localhost:3000");
  assert.equal(tabReportUrl("file:///secret.txt"), null);
  assert.equal(tabReportUrl("chrome://settings"), null);
  assert.equal(tabReportUrl(undefined), null);
});

test("caps the number of reported tabs", () => {
  const tabs = Array.from({ length: MAX_REPORTED_TABS + 5 }, (_, index) => ({
    url: `https://site${index}.example/`,
    title: `Site ${index}`,
    active: false,
    windowId: 1,
  }));
  assert.equal(selectOpenTabs(tabs, 1).length, MAX_REPORTED_TABS);
});

test("trims oversized tab reports by dropping icons before tabs", () => {
  const tabs = [
    { url: "https://one.example/", title: "One", active: true, icon: "x".repeat(100) },
    { url: "https://two.example/", title: "Two", active: false, icon: "y".repeat(100) },
  ];
  const withoutIcons = trimReportedTabs(tabs, 180);
  assert.equal(withoutIcons.length, 2);
  assert.equal(withoutIcons[0].icon, undefined);
  assert.equal(withoutIcons[1].icon, undefined);
  assert.deepEqual(trimReportedTabs(tabs, 10).map((tab) => tab.url), []);
  assert.deepEqual(tabs[0], {
    url: "https://one.example/",
    title: "One",
    active: true,
    icon: "x".repeat(100),
  });
});

test("measures tab report size in UTF-8 bytes", () => {
  const title = "你".repeat(60);
  const tabs = [
    { url: "https://a.example/", title, active: true, icon: "x".repeat(40) },
  ];
  const withoutIcon = [{ url: tabs[0].url, title, active: true }];
  const withoutIconBytes = new TextEncoder().encode(JSON.stringify(withoutIcon)).byteLength;
  assert.ok(JSON.stringify(tabs).length < withoutIconBytes);
  const trimmed = trimReportedTabs(tabs, withoutIconBytes);
  assert.equal(trimmed.length, 1);
  assert.equal(trimmed[0].icon, undefined);
});

test("manifests request tabs and the Chromium favicon API, but not favicon in Firefox", () => {
  const chromium = JSON.parse(
    readFileSync(path.join(repoRoot, "extension", "manifest.json"), "utf8"),
  );
  const firefox = JSON.parse(
    readFileSync(path.join(repoRoot, "extension-firefox", "manifest.json"), "utf8"),
  );
  for (const permission of ["tabs", "nativeMessaging", "declarativeNetRequest", "storage", "alarms"]) {
    assert.ok(chromium.permissions.includes(permission), `chromium ${permission}`);
    assert.ok(firefox.permissions.includes(permission), `firefox ${permission}`);
  }
  assert.ok(chromium.permissions.includes("favicon"));
  assert.equal(firefox.permissions.includes("favicon"), false);
});

test("the Chromium manifest pins a stable extension ID via its key", () => {
  const chromium = JSON.parse(
    readFileSync(path.join(repoRoot, "extension", "manifest.json"), "utf8"),
  );
  const firefox = JSON.parse(
    readFileSync(path.join(repoRoot, "extension-firefox", "manifest.json"), "utf8"),
  );
  assert.equal(typeof chromium.key, "string");
  assert.equal(firefox.key, undefined);
  // Chromium derives an unpacked extension's ID from the SHA-256 of the
  // DER public key: first 32 hex chars mapped 0-9a-f to a-p.
  const der = Buffer.from(chromium.key, "base64");
  const digest = createHash("sha256").update(der).digest("hex");
  const id = digest
    .slice(0, 32)
    .split("")
    .map((c) => String.fromCharCode("a".charCodeAt(0) + parseInt(c, 16)))
    .join("");
  assert.equal(id, "ieebkimalkobjnkhagllclndigjcohcj");
});
