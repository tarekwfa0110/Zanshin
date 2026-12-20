import { createSessionRules, normalizeWebsites } from "./rules.js";

const NATIVE_HOST = "com.tarek.zanshin";
const POLL_INTERVAL_MS = 2000;
const APPLIED_SESSION_KEY = "zanshinAppliedSession";
const EXPIRY_ALARM = "zanshin-session-expiry";
const MAX_TIMEOUT_MS = 2_147_483_647;
let nativePort = null;
let pollTimer = null;
let reconnectTimer = null;
let expiryTimer = null;
let isConnecting = false;
let lastAppliedSession = null;
let operationQueue = Promise.resolve();

function enqueueOperation(operation) {
  const result = operationQueue.then(() => operation());
  operationQueue = result.catch(() => {});
  return result;
}

async function publishStatus(status) {
  await chrome.storage.local.set({ zanshinStatus: status });
}

function createExpiryAlarm(when) {
  return Promise.resolve(chrome.alarms.create(EXPIRY_ALARM, { when }));
}

function clearExpiryAlarm() {
  return new Promise((resolve, reject) => {
    chrome.alarms.clear(EXPIRY_ALARM, () => {
      const error = chrome.runtime.lastError;
      if (error) reject(new Error(error.message));
      else resolve();
    });
  });
}

async function getAppliedSession() {
  const stored = await chrome.storage.local.get(APPLIED_SESSION_KEY);
  return stored[APPLIED_SESSION_KEY] || null;
}

async function clearExpirySchedule() {
  if (expiryTimer) clearTimeout(expiryTimer);
  expiryTimer = null;
  await clearExpiryAlarm();
}

async function replaceSessionRules(rules) {
  const current = await chrome.declarativeNetRequest.getSessionRules();
  await chrome.declarativeNetRequest.updateSessionRules({
    removeRuleIds: current.map((rule) => rule.id),
    addRules: rules,
  });
}

async function clearBlockingRules() {
  const current = await chrome.declarativeNetRequest.getSessionRules();
  if (current.length) {
    await chrome.declarativeNetRequest.updateSessionRules({
      removeRuleIds: current.map((rule) => rule.id),
      addRules: [],
    });
  }
  lastAppliedSession = null;
  await clearExpirySchedule();
  await chrome.storage.local.remove(APPLIED_SESSION_KEY);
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
    if (
      previous &&
      typeof previous.expiresAt === "number" &&
      previous.expiresAt > Date.now() &&
      typeof previous.sessionKey === "string" &&
      Array.isArray(previous.websites)
    ) {
      await chrome.storage.local.set({ [APPLIED_SESSION_KEY]: previous });
      if (await scheduleExpiry(previous.expiresAt)) {
        await replaceSessionRules(createSessionRules(previous.websites));
        lastAppliedSession = previous.sessionKey;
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
    const current = await chrome.declarativeNetRequest.getSessionRules();
    if (current.length) {
      await clearBlockingRules();
      await publishInactiveAfterExpiry();
    } else {
      lastAppliedSession = null;
      await clearExpirySchedule();
    }
    return;
  }
  if (
    applied.expiresAt <= Date.now() ||
    typeof applied.sessionKey !== "string" ||
    !Array.isArray(applied.websites)
  ) {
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
    const rules = createSessionRules(applied.websites);
    await replaceSessionRules(rules);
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
      await chrome.storage.local.set({ [APPLIED_SESSION_KEY]: appliedSession });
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

function connect() {
  if (isConnecting || nativePort) return;
  isConnecting = true;
  void publishStatus({ connected: false, healthy: false, active: false, error: "Connecting to Zanshin…" });

  try {
    const port = chrome.runtime.connectNative(NATIVE_HOST);
    nativePort = port;
    isConnecting = false;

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
      const error = chrome.runtime.lastError?.message || "Native host disconnected.";
      nativePort = null;
      isConnecting = false;
      if (pollTimer) clearInterval(pollTimer);
      pollTimer = null;
      void publishStatus({ connected: false, healthy: false, active: false, error });
      if (reconnectTimer) clearTimeout(reconnectTimer);
      reconnectTimer = setTimeout(connect, 5000);
    });

    requestState();
    pollTimer = setInterval(requestState, POLL_INTERVAL_MS);
  } catch (error) {
    nativePort = null;
    isConnecting = false;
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

chrome.runtime.onStartup.addListener(connectWhenReady);
chrome.runtime.onInstalled.addListener(connectWhenReady);
chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name !== EXPIRY_ALARM) return;
  void enqueueOperation(reconcileExpiry).catch(reportExpiryError);
});
chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "get_status") {
    chrome.storage.local.get("zanshinStatus").then(({ zanshinStatus }) => {
      sendResponse(zanshinStatus || { connected: false, healthy: false, active: false });
    });
    return true;
  }
});

connectWhenReady();
