import { createSessionRules } from "./rules.js";

const NATIVE_HOST = "com.tarek.zanshin";
const POLL_INTERVAL_MS = 2000;
let nativePort = null;
let pollTimer = null;
let reconnectTimer = null;
let isConnecting = false;
let lastAppliedSession = null;

async function publishStatus(status) {
  await chrome.storage.local.set({ zanshinStatus: status });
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

  const sessionKey = `${snapshot.session_id}:${snapshot.ends_at}:${(snapshot.allowed_websites || []).join(",")}`;
  if (sessionKey !== lastAppliedSession) {
    const rules = createSessionRules(snapshot.allowed_websites || []);
    const current = await chrome.declarativeNetRequest.getSessionRules();
    await chrome.declarativeNetRequest.updateSessionRules({
      removeRuleIds: current.map((rule) => rule.id),
      addRules: rules,
    });
    lastAppliedSession = sessionKey;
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
    const port = chrome.runtime.connectNative(NATIVE_HOST);
    nativePort = port;
    isConnecting = false;

    port.onMessage.addListener((message) => {
      void applySnapshot(message).catch((error) => {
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

chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type === "get_status") {
    chrome.storage.local.get("zanshinStatus").then(({ zanshinStatus }) => {
      sendResponse(zanshinStatus || { connected: false, healthy: false, active: false });
    });
    return true;
  }
});

connect();
