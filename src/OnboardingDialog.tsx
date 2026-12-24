import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RefObject } from "react";
import Dialog from "./Dialog";
import type { IntegrationStatus } from "./Settings";

type OnboardingDialogProps = {
  onClose: () => void;
  onOpenDiagnostics: () => void;
  returnFocusRef?: RefObject<HTMLElement | null>;
};

const CHROMIUM_EXTENSION_ID = /^[a-p]{32}$/;

export default function OnboardingDialog({
  onClose,
  onOpenDiagnostics,
  returnFocusRef,
}: OnboardingDialogProps) {
  const [status, setStatus] = useState<IntegrationStatus | null>(null);
  const [extensionId, setExtensionId] = useState("");
  const [isRegistering, setIsRegistering] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const loadStatus = useCallback(() => {
    invoke<IntegrationStatus>("get_integration_status")
      .then(setStatus)
      .catch((loadError: unknown) => setError(String(loadError)));
  }, []);

  useEffect(() => {
    loadStatus();
  }, [loadStatus]);

  const register = async () => {
    const trimmed = extensionId.trim().toLowerCase();
    setError(null);
    setMessage(null);
    if (!CHROMIUM_EXTENSION_ID.test(trimmed)) {
      setError("Enter the 32-character extension ID shown by Edge or Chrome (letters a-p only).");
      return;
    }
    setIsRegistering(true);
    try {
      const updated = await invoke<IntegrationStatus>("register_native_host", {
        extensionId: trimmed,
      });
      setStatus(updated);
      setMessage("Native host registered. Restart your browser, then reload the extension.");
    } catch (registerError) {
      setError(String(registerError));
    } finally {
      setIsRegistering(false);
    }
  };

  const connected = Boolean(status?.last_connection_at);
  const registeredCount =
    status?.browsers.filter((browser) => browser.registered && browser.manifest_valid).length ?? 0;

  return (
    <Dialog
      ariaLabel="Set up browser website blocking"
      className="onboarding-dialog"
      onClose={onClose}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">Browser guard setup</span>
        <button type="button" className="x" onClick={onClose} aria-label="Close">
          ×
        </button>
      </div>
      <h2>Block distracting websites</h2>
      <p>
        App blocking works on its own. To enforce each activity&apos;s website allowlist in Chrome
        and Edge, load the bundled extension and register the native host below.
      </p>

      <div className="onboarding-steps">
        <div className="onboarding-step">
          <b>1. Load the extension</b>
          <p>
            Open <code>edge://extensions</code> (or <code>chrome://extensions</code>), turn on
            Developer mode, choose <b>Load unpacked</b>, and select:
          </p>
          <code className="path-box">{status?.extension_dir ?? "Extension folder not found"}</code>
        </div>
        <div className="onboarding-step">
          <b>2. Register the native host</b>
          <p>Copy the 32-character ID shown on the extension card and paste it here.</p>
          <div className="onboarding-register">
            <input
              type="text"
              value={extensionId}
              spellCheck={false}
              placeholder="abcdefghijklmnopabcdefghijklmnop"
              aria-label="Extension ID"
              onChange={(event) => setExtensionId(event.target.value)}
            />
            <button
              type="button"
              className="btn"
              disabled={isRegistering}
              onClick={() => void register()}
            >
              {isRegistering ? "Registering..." : "Register"}
            </button>
          </div>
          {error && (
            <p role="alert" className="callout alert">
              {error}
            </p>
          )}
          {message && (
            <p role="status" className="field-note">
              {message}
            </p>
          )}
        </div>
        <div className="onboarding-step">
          <b>3. Restart the browser and check connection</b>
          <p>
            The extension popup should show <b>Connected</b>. Current status:
          </p>
          <ul className="onboarding-status">
            <li className={status?.host_executable_present ? "ok" : "warn"}>
              Native host executable: {status?.host_executable_present ? "found" : "missing"}
            </li>
            <li className={registeredCount > 0 ? "ok" : "warn"}>
              Browser registrations valid: {registeredCount}
            </li>
            <li className={connected ? "ok" : "warn"}>
              Extension connected:{" "}
              {status?.last_connection_at
                ? new Date(status.last_connection_at * 1000).toLocaleString()
                : "not yet detected"}
            </li>
          </ul>
        </div>
      </div>

      <div className="actions">
        <button type="button" className="textlink" onClick={onOpenDiagnostics}>
          Open diagnostics
        </button>
        <button type="button" className="btn" onClick={onClose}>
          Done
        </button>
      </div>
    </Dialog>
  );
}
