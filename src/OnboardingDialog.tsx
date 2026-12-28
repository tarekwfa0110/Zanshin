import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RefObject } from "react";
import Dialog from "./Dialog";
import type { IntegrationStatus } from "./Settings";

type OnboardingDialogProps = {
  onClose: () => void;
  returnFocusRef?: RefObject<HTMLElement | null>;
};

const CHROMIUM_EXTENSION_ID = /^[a-p]{32}$/;
const POLL_MS = 3000;

async function copyToClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export default function OnboardingDialog({ onClose, returnFocusRef }: OnboardingDialogProps) {
  const [status, setStatus] = useState<IntegrationStatus | null>(null);
  const [extensionId, setExtensionId] = useState("");
  const [chromiumId, setChromiumId] = useState("");
  const [showIdInput, setShowIdInput] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [isRegistering, setIsRegistering] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);

  const loadStatus = useCallback(() => {
    invoke<IntegrationStatus>("get_integration_status")
      .then(setStatus)
      .catch((loadError: unknown) => setError(String(loadError)));
  }, []);

  useEffect(() => {
    loadStatus();
    timerRef.current = window.setInterval(loadStatus, POLL_MS);
    return () => {
      if (timerRef.current !== null) window.clearInterval(timerRef.current);
    };
  }, [loadStatus]);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(null), 2500);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copyPath = async (key: string, value: string | null | undefined) => {
    if (!value) return;
    if (await copyToClipboard(value)) setCopied(key);
  };

  const register = async () => {
    const trimmed = extensionId.trim().toLowerCase();
    setError(null);
    setMessage(null);
    if (!CHROMIUM_EXTENSION_ID.test(trimmed)) {
      setError("Paste the 32-letter ID from your browser's extensions page.");
      return;
    }
    setIsRegistering(true);
    try {
      const updated = await invoke<IntegrationStatus>("register_native_host", {
        extensionId: trimmed,
      });
      setStatus(updated);
      setMessage("Done — restart your browser.");
    } catch (registerError) {
      setError(String(registerError));
    } finally {
      setIsRegistering(false);
    }
  };

  const registerFirefox = async () => {
    setError(null);
    setMessage(null);
    setIsRegistering(true);
    try {
      const updated = await invoke<IntegrationStatus>("register_firefox_host");
      setStatus(updated);
      setMessage("Done — restart Firefox.");
    } catch (registerError) {
      setError(String(registerError));
    } finally {
      setIsRegistering(false);
    }
  };

  const connected = Boolean(status?.last_connection_at);
  const chromiumRegistered =
    status?.browsers.some(
      (browser) =>
        browser.browser !== "Firefox" && browser.registered && browser.manifest_valid,
    ) ?? false;
  const firefoxRegistered =
    status?.browsers.some(
      (browser) => browser.browser === "Firefox" && browser.registered && browser.manifest_valid,
    ) ?? false;
  const alreadyRegistered = chromiumRegistered && firefoxRegistered;

  /** One primary action: register Firefox now, and Chromium as soon as its
   * ID is pasted below (Chromium extensions only connect once registered). */
  const primaryAction = async () => {
    setBusyAction("primary");
    setError(null);
    setMessage(null);
    try {
      const firefoxUpdated = await invoke<IntegrationStatus>("register_firefox_host");
      setStatus(firefoxUpdated);
      const trimmed = chromiumId.trim().toLowerCase();
      if (CHROMIUM_EXTENSION_ID.test(trimmed)) {
        const updated = await invoke<IntegrationStatus>("register_native_host", {
          extensionId: trimmed,
        });
        setStatus(updated);
        setMessage("Browser guard registered — restart your browser.");
      } else {
        setMessage(
          "Firefox registered. Paste your Chromium extension ID below to finish Chrome/Edge/Brave/Opera/Arc.",
        );
      }
    } catch (primaryError) {
      setError(String(primaryError));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <Dialog
      ariaLabel="Set up browser website blocking"
      className="onboarding-dialog"
      onClose={onClose}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">Website blocking</span>
        <button type="button" className="x" onClick={onClose} aria-label="Close">
          ×
        </button>
      </div>
      <h2>Block distracting websites</h2>
      <p>App blocking already works. This turns on website blocking too — about a minute.</p>

      {connected ? (
        <p className="onboarding-done" role="status">
          ✓ Connected — website blocking is on.
        </p>
      ) : alreadyRegistered ? (
        <p className="onboarding-done" role="status">
          ✓ Registered for Chrome, Edge, Brave, Opera, Arc, and Firefox. Restart your browser.
        </p>
      ) : (
        <div className="onboarding-one">
          <button
            type="button"
            className="btn"
            disabled={busyAction === "primary"}
            onClick={() => void primaryAction()}
          >
            {busyAction === "primary" ? "Connecting…" : "Connect my browser"}
          </button>
          <p className="field-note">
            Registers Firefox instantly. For Chrome/Edge/Brave/Opera/Arc, load the extension
            (below), paste its ID here, then press Connect again:
          </p>
          <div className="onboarding-register">
            <input
              type="text"
              value={chromiumId}
              spellCheck={false}
              placeholder="Chromium extension ID (32 letters a–p)"
              aria-label="Chromium extension ID"
              onChange={(event) => setChromiumId(event.target.value)}
            />
          </div>
        </div>
      )}

      <div className="onboarding-row">
        <span>
          <b>1 · Copy this folder</b>
          <code className="path-box">{status?.extension_dir ?? "…"}</code>
        </span>
        <button
          type="button"
          className="btn btn-ghost"
          disabled={!status?.extension_dir}
          onClick={() => void copyPath("chromium", status?.extension_dir)}
        >
          {copied === "chromium" ? "Copied ✓" : "Copy path"}
        </button>
      </div>
      <p className="field-note">
        In Chrome, Edge, Brave, Opera, or Arc: open <code>chrome://extensions</code>, enable{" "}
        <b>Developer mode</b>, <b>Load unpacked</b>, paste the path.
      </p>

      <details className="onboarding-more">
        <summary>Firefox instead?</summary>
        <div className="onboarding-row">
          <span>
            <b>Firefox folder</b>
            <code className="path-box">{status?.firefox_extension_dir ?? "…"}</code>
          </span>
          <button
            type="button"
            className="btn btn-ghost"
            disabled={!status?.firefox_extension_dir}
            onClick={() => void copyPath("firefox", status?.firefox_extension_dir)}
          >
            {copied === "firefox" ? "Copied ✓" : "Copy path"}
          </button>
        </div>
        <p className="field-note">
          Open <code>about:debugging#/runtime/this-firefox</code> → <b>Load Temporary Add-on</b>{" "}
          → pick <code>manifest.json</code> in that folder. It resets when Firefox restarts.
        </p>
        <button
          type="button"
          className="btn btn-ghost"
          disabled={isRegistering}
          onClick={() => void registerFirefox()}
        >
          Register Firefox host
        </button>
      </details>

      <details className="onboarding-more">
        <summary>Need to paste an extension ID?</summary>
        {showIdInput ? (
          <div className="onboarding-register">
            <input
              type="text"
              value={extensionId}
              spellCheck={false}
              placeholder="32-letter ID from the extensions page"
              aria-label="Extension ID"
              onChange={(event) => setExtensionId(event.target.value)}
            />
            <button
              type="button"
              className="btn"
              disabled={isRegistering}
              onClick={() => void register()}
            >
              {isRegistering ? "Registering…" : "Register"}
            </button>
          </div>
        ) : (
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => setShowIdInput(true)}
          >
            Paste extension ID
          </button>
        )}
      </details>

      {error && (
        <p role="alert" className="callout alert onboarding-msg">
          {error}
        </p>
      )}
      {message && (
        <p role="status" className="field-note onboarding-msg">
          {message}
        </p>
      )}

      <div className="actions">
        <button type="button" className="btn" onClick={onClose}>
          Done
        </button>
      </div>
    </Dialog>
  );
}
