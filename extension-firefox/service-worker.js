import { createSessionRules, normalizeWebsites } from "./rules.js";
import {
  MAX_TAB_ICON_LENGTH,
  selectOpenTabs,
  tabReportUrl,
  trimReportedTabs,
} from "./tabs.js";

const ext = globalThis.browser ?? globalThis.chrome;
const isFirefox = (() => {
  try {
    return ext.runtime.getURL("").startsWith("moz-extension://");
  } catch {
    return false;
  }
})();
const NATIVE_HOST = "com.tarek.zanshin";
const POLL_INTERVAL_MS = 2000;
const TAB_REPORT_DEBOUNCE_MS = 400;
const TAB_REPORT_INTERVAL_MS = 30000;
const TAB_ICON_SIZE = 32;
const TAB_ICON_TIMEOUT_MS = 4000;
const TAB_ICON_MAX_BLOB_BYTES = 11_000;
const TAB_ICON_CACHE_LIMIT = 256;
const APPLIED_SESSION_KEY = "zanshinAppliedSession";
const EXPIRY_ALARM = "zanshin-session-expiry";
const MAX_TIMEOUT_MS = 2_147_483_647;
let nativePort = null;
let pollTimer = null;
let reconnectTimer = null;
let expiryTimer = null;
let tabReportInterval = null;
let tabReportDebounce = null;
let isConnecting = false;
let lastAppliedSession = null;
let lastTabReportJson = "";
let tabReportForce = false;
let tabReportSequence = 0;
let operationQueue = Promise.resolve();
const tabIconCache = new Map();

function enqueueOperation(operation) {
  const result = operationQueue.then(() => operation());
  operationQueue = result.catch(() => {});
  return result;
}

async function publishStatus(status) {
  await ext.storage.local.set({ zanshinStatus: status });
}

function createExpiryAlarm(when) {
  return Promise.resolve(ext.alarms.create(EXPIRY_ALARM, { when }));
}

function clearExpiryAlarm() {
  if (globalThis.browser) {
    return globalThis.browser.alarms.clear(EXPIRY_ALARM);
  }
  return new Promise((resolve, reject) => {
    ext.alarms.clear(EXPIRY_ALARM, () => {
      const error = ext.runtime.lastError;
      if (error) reject(new Error(error.message));
      else resolve();
    });
  });
}

async function getAppliedSession() {
  const stored = await ext.storage.local.get(APPLIED_SESSION_KEY);
  return stored[APPLIED_SESSION_KEY] || null;
}

async function clearExpirySchedule() {
  if (expiryTimer) clearTimeout(expiryTimer);
  expiryTimer = null;
  await clearExpiryAlarm();
}

async function replaceSessionRules(rules) {
  const current = await ext.declarativeNetRequest.getSessionRules();
  await ext.declarativeNetRequest.updateSessionRules({
    removeRuleIds: current.map((rule) => rule.id),
    addRules: rules,
  });
}

async function clearBlockingRules() {
  const current = await ext.declarativeNetRequest.getSessionRules();
  if (current.length) {
    await ext.declarativeNetRequest.updateSessionRules({
      removeRuleIds: current.map((rule) => rule.id),
      addRules: [],
    });
  }
  lastAppliedSession = null;
  await clearExpirySchedule();
  await ext.storage.local.remove(APPLIED_SESSION_KEY);
}

function reportExpiryError(error) {
  void publishStatus({
    connected: Boolean(nativePort),
    healthy: false,
    active: false,
    error: String(error),
  });
}

async function publishInactiveAfterExpiry() {
  const connected = Boolean(nativePort);
  await publishStatus({
    connected,
    healthy: connected,
    active: false,
    allowedWebsites: [],
    ...(connected
      ? {}
      : { error: "The focus session ended before Focus Guard could reconnect." }),
  });
}

async function scheduleExpiry(expiresAtMs) {
  if (expiryTimer) clearTimeout(expiryTimer);
  expiryTimer = null;
  const remaining = expiresAtMs - Date.now();
  if (remaining <= 0) return false;
  expiryTimer = setTimeout(() => {
    void enqueueOperation(reconcileExpiry).catch(reportExpiryError);
  }, Math.min(remaining, MAX_TIMEOUT_MS));
  try {
    await createExpiryAlarm(expiresAtMs);
  } catch (error) {
    if (expiryTimer) clearTimeout(expiryTimer);
    expiryTimer = null;
    throw error;
  }
  return true;
}

async function restorePreviousApply(previous) {
  try {
    if (previous && typeof previous.expiresAt === "number" && previous.expiresAt > Date.now()) {
      await ext.storage.local.set({ [APPLIED_SESSION_KEY]: previous });
      if (await scheduleExpiry(previous.expiresAt)) {
        // Legacy expiry-only records keep their current rules until a
        // fresh snapshot supplies the fingerprint.
        if (typeof previous.sessionKey === "string" && Array.isArray(previous.websites)) {
          await replaceSessionRules(createSessionRules(previous.websites));
          lastAppliedSession = previous.sessionKey;
        }
        return;
      }
    }
    await clearBlockingRules();
  } catch {
    await clearBlockingRules().catch(() => {});
  }
}

async function reconcileExpiry() {
  const applied = await getAppliedSession();
  if (!applied || typeof applied.expiresAt !== "number") {
    const current = await ext.declarativeNetRequest.getSessionRules();
    if (current.length) {
      await clearBlockingRules();
      await publishInactiveAfterExpiry();
    } else {
      lastAppliedSession = null;
      await clearExpirySchedule();
    }
    return;
  }
  if (applied.expiresAt <= Date.now()) {
    await clearBlockingRules();
    await publishInactiveAfterExpiry();
    return;
  }
  if (typeof applied.sessionKey !== "string" || !Array.isArray(applied.websites)) {
    // Legacy expiry-only record from a previous extension version: keep
    // the current rules and expiry until a fresh snapshot supplies the
    // fingerprint (the next poll does this while connected).
    if (await scheduleExpiry(applied.expiresAt)) return;
    await clearBlockingRules();
    await publishInactiveAfterExpiry();
    return;
  }

  try {
    if (!(await scheduleExpiry(applied.expiresAt))) {
      await clearBlockingRules();
      await publishInactiveAfterExpiry();
      return;
    }
    // Reinstall the fingerprint's rules: an interrupted successor apply
    // must not leave predecessor rules live under the successor deadline.
    await replaceSessionRules(createSessionRules(applied.websites));
    lastAppliedSession = applied.sessionKey;
  } catch (error) {
    await clearBlockingRules().catch(() => {});
    throw error;
  }
}

async function applySnapshot(snapshot) {
  if (!snapshot?.ok) {
    await publishStatus({
      connected: true,
      healthy: false,
      active: false,
      error: snapshot?.error || "Zanshin returned an invalid response.",
    });
    return;
  }

  if (!snapshot.active) {
    await clearBlockingRules();
    await publishStatus({
      connected: true,
      healthy: true,
      active: false,
      allowedWebsites: [],
    });
    return;
  }

  const expiresAt = snapshot.ends_at * 1000;
  if (!Number.isFinite(expiresAt) || expiresAt <= Date.now()) {
    await clearBlockingRules();
    await publishStatus({
      connected: true,
      healthy: true,
      active: false,
      allowedWebsites: [],
    });
    return;
  }

  const websites = normalizeWebsites(snapshot.allowed_websites || []);
  const sessionKey = `${snapshot.session_id}:${snapshot.ends_at}:${websites.join(",")}`;
  if (sessionKey !== lastAppliedSession) {
    const rules = createSessionRules(websites);
    const appliedSession = { expiresAt, sessionKey, websites };
    const previousApplied = await getAppliedSession();
    try {
      await ext.storage.local.set({ [APPLIED_SESSION_KEY]: appliedSession });
      if (!(await scheduleExpiry(expiresAt))) {
        await clearBlockingRules();
        await publishInactiveAfterExpiry();
        return;
      }
      await replaceSessionRules(rules);
      lastAppliedSession = sessionKey;
    } catch (error) {
      await restorePreviousApply(previousApplied);
      throw error;
    }
  }

  await publishStatus({
    connected: true,
    healthy: true,
    active: true,
    sessionId: snapshot.session_id,
    endsAt: snapshot.ends_at,
    allowedWebsites: websites,
  });
}

function requestState() {
  if (!nativePort) return;
  try {
    nativePort.postMessage({ type: "get_state" });
  } catch (error) {
    void publishStatus({
      connected: false,
      healthy: false,
      active: false,
      error: String(error),
    });
  }
}

function cacheTabIcon(key, value) {
  if (tabIconCache.size >= TAB_ICON_CACHE_LIMIT) {
    const oldest = tabIconCache.keys().next().value;
    if (oldest !== undefined) tabIconCache.delete(oldest);
  }
  tabIconCache.set(key, value);
}

function blobToDataUrl(blob) {
  return blob.arrayBuffer().then((buffer) => {
    const bytes = new Uint8Array(buffer);
    let binary = "";
    const chunk = 0x8000;
    for (let index = 0; index < bytes.length; index += chunk) {
      binary += String.fromCharCode(...bytes.subarray(index, index + chunk));
    }
    const type = blob.type?.startsWith("image/") ? blob.type : "image/png";
    return `data:${type};base64,${btoa(binary)}`;
  });
}

async function fetchIconDataUrl(url) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), TAB_ICON_TIMEOUT_MS);
  try {
    const response = await fetch(url, { signal: controller.signal });
    if (!response.ok) return null;
    const blob = await response.blob();
    if (blob.size === 0 || blob.size > TAB_ICON_MAX_BLOB_BYTES) return null;
    const dataUrl = await blobToDataUrl(blob);
    return dataUrl.length <= MAX_TAB_ICON_LENGTH ? dataUrl : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

function validIconValue(value) {
  if (typeof value !== "string" || value.length > MAX_TAB_ICON_LENGTH) return null;
  if (value.startsWith("data:image/")) return value;
  return null;
}

function chromiumFaviconUrl(pageUrl) {
  const iconUrl = new URL(ext.runtime.getURL("/_favicon/"));
  iconUrl.searchParams.set("pageUrl", pageUrl);
  iconUrl.searchParams.set("size", String(TAB_ICON_SIZE));
  return iconUrl.href;
}

function iconLookupUrls(tabUrl) {
  const urls = [tabUrl];
  try {
    const origin = new URL(tabUrl).origin;
    if (origin !== tabUrl) urls.push(origin);
  } catch {
    // Keep the original URL only.
  }
  return urls;
}

async function resolveTabIcon(tab) {
  if (!isFirefox) {
    // Chromium's favicon API reads the browser's local icon cache, so icons
    // work offline and never load remote URLs in the desktop webview.
    const cacheKey = `chromium:${tab.url}`;
    if (tabIconCache.has(cacheKey)) return tabIconCache.get(cacheKey);
    for (const pageUrl of iconLookupUrls(tab.url)) {
      const icon = await fetchIconDataUrl(chromiumFaviconUrl(pageUrl));
      if (icon) {
        cacheTabIcon(cacheKey, icon);
        return icon;
      }
    }
    const fallback = validIconValue(tab.favIconUrl);
    if (fallback) cacheTabIcon(cacheKey, fallback);
    return fallback;
  }
  // Firefox exposes favicons as data URIs, which are sent as-is. Remote
  // favicon URLs are skipped so the desktop app never fetches web content.
  return validIconValue(tab.favIconUrl);
}

async function reportTabs(force = false) {
  const port = nativePort;
  if (!port) return;
  const sequence = ++tabReportSequence;
  let focusedWindowId = null;
  try {
    const focused = await ext.windows.getLastFocused();
    focusedWindowId = focused?.id ?? null;
  } catch {
    focusedWindowId = null;
  }
  let tabs;
  try {
    tabs = await ext.tabs.query({});
  } catch {
    return;
  }
  if (nativePort !== port || sequence !== tabReportSequence) return;
  const selected = selectOpenTabs(tabs, focusedWindowId);
  const reportedTabs = await Promise.all(
    selected.map(async (tab) => {
      const icon = await resolveTabIcon(tab).catch(() => null);
      const url = tabReportUrl(tab.url);
      return {
        url,
        title: tab.title,
        active: tab.active,
        ...(icon ? { icon } : {}),
      };
    }),
  );
  if (nativePort !== port || sequence !== tabReportSequence) return;
  const trimmed = trimReportedTabs(reportedTabs);
  const reportJson = JSON.stringify(trimmed);
  if (!force && reportJson === lastTabReportJson) return;
  if (nativePort !== port || sequence !== tabReportSequence) return;
  try {
    port.postMessage({ type: "report_tabs", tabs: trimmed });
    lastTabReportJson = reportJson;
  } catch {
    // The port's disconnect handler will reconnect and report again.
  }
}

function scheduleTabReport(delay = TAB_REPORT_DEBOUNCE_MS, force = false) {
  tabReportForce = tabReportForce || force;
  if (tabReportDebounce) clearTimeout(tabReportDebounce);
  tabReportDebounce = setTimeout(() => {
    tabReportDebounce = null;
    const shouldForce = tabReportForce;
    tabReportForce = false;
    void reportTabs(shouldForce).catch(() => {});
  }, delay);
}

function connect() {
  if (isConnecting || nativePort) return;
  isConnecting = true;
  void publishStatus({ connected: false, healthy: false, active: false, error: "Connecting to Zanshin…" });

  try {
    const port = ext.runtime.connectNative(NATIVE_HOST);
    nativePort = port;
    isConnecting = false;
    lastTabReportJson = "";

    port.onMessage.addListener((message) => {
      void enqueueOperation(() => applySnapshot(message)).catch((error) => {
        void publishStatus({
          connected: true,
          healthy: false,
          active: false,
          error: String(error),
        });
      });
    });

    port.onDisconnect.addListener(() => {
      const error = ext.runtime.lastError?.message || "Native host disconnected.";
      nativePort = null;
      isConnecting = false;
      lastTabReportJson = "";
      if (pollTimer) clearInterval(pollTimer);
      pollTimer = null;
      if (tabReportInterval) clearInterval(tabReportInterval);
      tabReportInterval = null;
      if (tabReportDebounce) clearTimeout(tabReportDebounce);
      tabReportDebounce = null;
      tabReportForce = false;
      void publishStatus({ connected: false, healthy: false, active: false, error });
      if (reconnectTimer) clearTimeout(reconnectTimer);
      reconnectTimer = setTimeout(connect, 5000);
    });

    requestState();
    pollTimer = setInterval(requestState, POLL_INTERVAL_MS);
    scheduleTabReport(0);
    // Refresh the report heartbeat even when no tab changed so the desktop
    // app keeps treating the open-tab list as fresh.
    tabReportInterval = setInterval(
      () => scheduleTabReport(0, true),
      TAB_REPORT_INTERVAL_MS,
    );
  } catch (error) {
    nativePort = null;
    isConnecting = false;
    if (tabReportInterval) clearInterval(tabReportInterval);
    tabReportInterval = null;
    void publishStatus({ connected: false, healthy: false, active: false, error: String(error) });
    if (reconnectTimer) clearTimeout(reconnectTimer);
    reconnectTimer = setTimeout(connect, 5000);
  }
}

async function reconcileOnStartup() {
  try {
    await enqueueOperation(reconcileExpiry);
  } catch (error) {
    await publishStatus({
      connected: false,
      healthy: false,
      active: false,
      error: String(error),
    });
  }
}

const startupReconciliation = reconcileOnStartup();
function connectWhenReady() {
  void startupReconciliation.finally(connect);
}

ext.runtime.onStartup.addListener(connectWhenReady);
ext.runtime.onInstalled.addListener(connectWhenReady);
ext.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name !== EXPIRY_ALARM) return;
  void enqueueOperation(reconcileExpiry).catch(reportExpiryError);
});
ext.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "get_status") {
    ext.storage.local.get("zanshinStatus").then(({ zanshinStatus }) => {
      sendResponse(zanshinStatus || { connected: false, healthy: false, active: false });
    });
    return true;
  }
});

for (const event of [
  ext.tabs?.onCreated,
  ext.tabs?.onRemoved,
  ext.tabs?.onActivated,
  ext.tabs?.onReplaced,
  ext.windows?.onFocusChanged,
]) {
  event?.addListener(() => scheduleTabReport());
}

ext.tabs?.onUpdated?.addListener((_tabId, changeInfo, tab) => {
  // Refetch a tab's icon once its favicon or load state changes so a
  // placeholder shown during loading is not cached indefinitely.
  if (changeInfo?.favIconUrl !== undefined || changeInfo?.status === "complete") {
    const url = tab?.url || changeInfo?.url;
    if (url) tabIconCache.delete(`chromium:${url}`);
  }
  scheduleTabReport();
});

connectWhenReady();
