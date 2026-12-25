import { createSessionRules } from "./rules.js";

const ext = globalThis.browser ?? globalThis.chrome;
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
      if (await scheduleExpiry(previous.expiresAt)) return;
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
  if (applied.expiresAt > Date.now() && (await scheduleExpiry(applied.expiresAt))) {
    return;
  }
  await clearBlockingRules();
  await publishInactiveAfterExpiry();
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

  const sessionKey = `${snapshot.session_id}:${snapshot.ends_at}:${(snapshot.allowed_websites || []).join(",")}`;
  if (sessionKey !== lastAppliedSession) {
    const rules = createSessionRules(snapshot.allowed_websites || []);
    const previousApplied = await getAppliedSession();
    try {
      await ext.storage.local.set({ [APPLIED_SESSION_KEY]: { expiresAt } });
      if (!(await scheduleExpiry(expiresAt))) {
        await clearBlockingRules();
        await publishInactiveAfterExpiry();
        return;
      }
      const current = await ext.declarativeNetRequest.getSessionRules();
      await ext.declarativeNetRequest.updateSessionRules({
        removeRuleIds: current.map((rule) => rule.id),
        addRules: rules,
      });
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
    allowedWebsites: (snapshot.allowed_websites || []).map((domain) => domain.toLowerCase()),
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
    const port = ext.runtime.connectNative(NATIVE_HOST);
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
      const error = ext.runtime.lastError?.message || "Native host disconnected.";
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

connectWhenReady();
