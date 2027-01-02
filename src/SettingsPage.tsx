import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check, type Update } from "@tauri-apps/plugin-updater";
import type { AppCandidate } from "./Activity";
import CandidatePicker from "./CandidatePicker";
import type { PickerCandidate } from "./CandidatePicker";
import DiagnosticsSection from "./DiagnosticsPage";
import { DEFAULT_SETTINGS, type Settings, type ThemeMode } from "./Settings";
import { applyTheme, isThemeMode } from "./theme";
import { ZOOM_MAX, ZOOM_MIN } from "./useZoom";

const PICKER_SOURCE_ORDER = ["running", "installed", "shortcut", "other"];
const PICKER_SOURCE_LABELS: Record<string, string> = {
  running: "Running apps",
  installed: "Installed apps",
  shortcut: "Start Menu shortcuts",
  other: "Other",
};

type SettingsPageProps = {
  onOpenOnboarding: () => void;
  zoomLevel: number;
  onZoomChange: (next: number) => void;
};

export default function SettingsPage({
  onOpenOnboarding,
  zoomLevel,
  onZoomChange,
}: SettingsPageProps) {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [isLoading, setIsLoading] = useState(true);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedMessage, setSavedMessage] = useState<string | null>(null);
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [autostartAvailable, setAutostartAvailable] = useState(true);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [appCandidates, setAppCandidates] = useState<AppCandidate[]>([]);
  const [appLoading, setAppLoading] = useState(true);
  const [appError, setAppError] = useState<string | null>(null);
  const appRequest = useRef(0);
  const [hasLoadedSettings, setHasLoadedSettings] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<string | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [isCheckingUpdate, setIsCheckingUpdate] = useState(false);
  const [isInstallingUpdate, setIsInstallingUpdate] = useState(false);
  const [availableUpdate, setAvailableUpdate] = useState<Update | null>(null);

  const loadSettings = async () => {
    setError(null);
    setIsLoading(true);
    try {
      const loaded = await invoke<Settings>("get_settings");
      setSettings(loaded);
      setHasLoadedSettings(true);
    } catch (loadError) {
      setError(String(loadError));
    } finally {
      setIsLoading(false);
    }
  };

  const loadApps = () => {
    const requestId = ++appRequest.current;
    setAppLoading(true);
    setAppError(null);
    invoke<AppCandidate[]>("get_app_candidates")
      .then((result) => {
        if (appRequest.current === requestId) setAppCandidates(result);
      })
      .catch((loadError: unknown) => {
        if (appRequest.current === requestId) setAppError(String(loadError));
      })
      .finally(() => {
        if (appRequest.current === requestId) setAppLoading(false);
      });
  };

  useEffect(() => {
    let cancelled = false;
    void loadSettings();
    loadApps();
    invoke<boolean>("get_autostart_enabled")
      .then((enabled) => {
        if (!cancelled) setAutostartEnabled(enabled);
      })
      .catch(() => {
        if (!cancelled) setAutostartAvailable(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const update = <Key extends keyof Settings>(key: Key, value: Settings[Key]) => {
    setSavedMessage(null);
    setSettings((current) => ({ ...current, [key]: value }));
  };

  const pickerCandidates = useMemo<PickerCandidate[]>(
    () =>
      appCandidates.map((candidate) => ({
        value: candidate.exe,
        label: candidate.name,
        source: candidate.source,
        icon: candidate.icon,
      })),
    [appCandidates],
  );

  const handleThemeChange = (value: string) => {
    const mode: ThemeMode = isThemeMode(value) ? value : "system";
    applyTheme(mode);
    update("theme", mode);
  };

  const handleSave = async () => {
    if (!hasLoadedSettings) return;
    setError(null);
    setSavedMessage(null);
    setIsSaving(true);
    try {
      const saved = await invoke<Settings>("update_settings", { settings });
      setSettings(saved);
      setSavedMessage("Settings saved.");
    } catch (saveError) {
      setError(String(saveError));
    } finally {
      setIsSaving(false);
    }
  };

  const checkForUpdates = async () => {
    setUpdateError(null);
    setUpdateStatus("Checking for updates...");
    setIsCheckingUpdate(true);
    if (availableUpdate) {
      await availableUpdate.close().catch(() => {});
      setAvailableUpdate(null);
    }
    try {
      const update = await check();
      if (!update) {
        setUpdateStatus("Zanshin is up to date.");
      } else {
        setAvailableUpdate(update);
        setUpdateStatus(`Zanshin ${update.version} is available.`);
      }
    } catch (checkError) {
      setUpdateStatus(null);
      setUpdateError(String(checkError));
    } finally {
      setIsCheckingUpdate(false);
    }
  };

  const installUpdate = async () => {
    if (!availableUpdate) return;
    setUpdateError(null);
    setIsInstallingUpdate(true);
    setUpdateStatus("Downloading update...");
    try {
      await availableUpdate.downloadAndInstall((event) => {
        if (event.event === "Started") {
          setUpdateStatus("Downloading update...");
        } else if (event.event === "Finished") {
          setUpdateStatus("Installing update...");
        }
      });
      setAvailableUpdate(null);
      setUpdateStatus("Update installed. Restart Zanshin if it does not reopen automatically.");
    } catch (installError) {
      setUpdateStatus(null);
      setUpdateError(String(installError));
    } finally {
      setIsInstallingUpdate(false);
    }
  };

  const toggleAutostart = async (enabled: boolean) => {
    setAutostartBusy(true);
    setError(null);
    try {
      const actual = await invoke<boolean>("set_autostart_enabled", { enabled });
      setAutostartEnabled(actual);
    } catch (autostartError) {
      setError(String(autostartError));
    } finally {
      setAutostartBusy(false);
    }
  };

  if (isLoading) {
    return (
      <main className="library settings-page">
        <p className="loading">Loading settings...</p>
      </main>
    );
  }

  return (
    <main className="library settings-page">
      <div className="lib-head">
        <h1>Settings</h1>
      </div>

      {error && (
        <p role="alert" className="callout alert">
          {error}
        </p>
      )}

      <section className="panel settings-panel" aria-label="Enforcement settings">
        <h2>Enforcement</h2>
        <label className="field-row">
          <span>
            <b>Grace period</b>
            <small>Seconds between asking an app to close and forcing it closed.</small>
          </span>
          <input
            type="number"
            min={0}
            max={60}
            step={1}
            value={settings.grace_period_secs}
            onChange={(event) => {
              const parsed = Number(event.target.value);
              if (!Number.isNaN(parsed)) {
                update("grace_period_secs", Math.max(0, Math.min(60, Math.round(parsed))));
              }
            }}
          />
        </label>
        <label className="field-row">
          <span>
            <b>Keep Chrome/Edge open during sessions</b>
            <small>When the activity allows websites, Focus Guard restricts sites inside them.</small>
          </span>
          <input
            type="checkbox"
            checked={settings.browser_exemption_enabled}
            onChange={(event) => update("browser_exemption_enabled", event.target.checked)}
          />
        </label>
        <CandidatePicker
          id="never_close_apps_picker"
          label="Never close these apps"
          selected={settings.extra_protected_apps}
          onChange={(next) => update("extra_protected_apps", next)}
          candidates={pickerCandidates}
          loading={appLoading}
          error={appError}
          onRetry={loadApps}
          sourceOrder={PICKER_SOURCE_ORDER}
          sourceLabels={PICKER_SOURCE_LABELS}
          placeholder="Search apps or type an executable, e.g. obs64.exe"
          freeTextLabel="Add app"
          iconKind="app"
          disabled={isSaving}
        />
        <label className="field-row">
          <span>
            <b>Reopen closed apps automatically</b>
            <small>Restore apps Zanshin closed as soon as the session ends.</small>
          </span>
          <input
            type="checkbox"
            checked={settings.auto_reopen_closed_apps}
            disabled={isSaving}
            onChange={(event) => update("auto_reopen_closed_apps", event.target.checked)}
          />
        </label>
      </section>

      <section className="panel settings-panel" aria-label="Notification settings">
        <h2>Notifications</h2>
        <label className="field-row">
          <span>Notify when a session starts</span>
          <input
            type="checkbox"
            checked={settings.notify_session_start}
            onChange={(event) => update("notify_session_start", event.target.checked)}
          />
        </label>
        <label className="field-row">
          <span>Notify five minutes before a session ends</span>
          <input
            type="checkbox"
            checked={settings.notify_five_minute_warning}
            onChange={(event) =>
              update("notify_five_minute_warning", event.target.checked)
            }
          />
        </label>
        <label className="field-row">
          <span>Notify when a session ends</span>
          <input
            type="checkbox"
            checked={settings.notify_expiry}
            onChange={(event) => update("notify_expiry", event.target.checked)}
          />
        </label>
        <label className="field-row">
          <span>Notify when a distracting app is closed</span>
          <input
            type="checkbox"
            checked={settings.notify_blocked_apps}
            onChange={(event) => update("notify_blocked_apps", event.target.checked)}
          />
        </label>
        <label className="field-row">
          <span>Notify when an update is available</span>
          <input
            type="checkbox"
            checked={settings.notify_updates}
            onChange={(event) => update("notify_updates", event.target.checked)}
          />
        </label>
      </section>

      <section className="panel settings-panel" aria-label="Application updates">
        <h2>Updates</h2>
        <div className="field-row">
          <span>
            <b>Check for updates</b>
            <small>Signed updates from the release feed.</small>
          </span>
          <button
            type="button"
            className="btn"
            disabled={isCheckingUpdate || isInstallingUpdate}
            onClick={() => void checkForUpdates()}
          >
            {isCheckingUpdate ? "Checking..." : "Check for updates"}
          </button>
        </div>
        {availableUpdate && (
          <div className="field-row">
            <span>
              <b>Version {availableUpdate.version}</b>
              {availableUpdate.body && <small>{availableUpdate.body}</small>}
            </span>
            <button
              type="button"
              className="btn"
              disabled={isInstallingUpdate}
              onClick={() => void installUpdate()}
            >
              {isInstallingUpdate ? "Installing..." : "Install update"}
            </button>
          </div>
        )}
        {updateStatus && (
          <p role="status" className="field-note">
            {updateStatus}
          </p>
        )}
        {updateError && (
          <p role="alert" className="callout alert">
            {updateError}
          </p>
        )}
      </section>

      <section className="panel settings-panel" aria-label="Startup settings">
        <h2>Startup and browser guard</h2>
        <div className="field-row">
          <span>
            <b>Launch at sign-in</b>
            <small>Start minimized in the tray.</small>
          </span>
          <input
            type="checkbox"
            disabled={!autostartAvailable || autostartBusy}
            checked={autostartEnabled}
            onChange={(event) => void toggleAutostart(event.target.checked)}
          />
        </div>
        {!autostartAvailable && (
          <p className="field-note">Autostart is not available on this platform.</p>
        )}
        <div className="field-row">
          <span>
            <b>Browser guard setup</b>
            <small>Register the native host and check that the extension is connected.</small>
          </span>
          <button type="button" className="btn" onClick={onOpenOnboarding}>
            Setup guide
          </button>
        </div>
      </section>

      <section className="panel settings-panel" aria-label="Appearance settings">
        <h2>Appearance</h2>
        <label className="field-row">
          <span>
            <b>Theme</b>
            <small>System follows your OS appearance.</small>
          </span>
          <select
            value={settings.theme ?? "system"}
            onChange={(event) => handleThemeChange(event.target.value)}
            disabled={isSaving}
            aria-label="Theme"
          >
            <option value="system">System</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </label>
        <div className="field-row">
          <span>
            <b>Zoom</b>
            <small>Or hold Ctrl and scroll, Ctrl +/−, Ctrl+0 to reset.</small>
          </span>
          <span className="zoom-controls">
            <button
              type="button"
              className="btn btn-ghost zoom-btn"
              disabled={zoomLevel <= ZOOM_MIN}
              onClick={() => onZoomChange(zoomLevel - 0.1)}
              aria-label="Zoom out"
            >
              −
            </button>
            <span className="zoom-value">{Math.round(zoomLevel * 100)}%</span>
            <button
              type="button"
              className="btn btn-ghost zoom-btn"
              disabled={zoomLevel >= ZOOM_MAX}
              onClick={() => onZoomChange(zoomLevel + 0.1)}
              aria-label="Zoom in"
            >
              +
            </button>
            <button
              type="button"
              className="textlink"
              disabled={zoomLevel === 1}
              onClick={() => onZoomChange(1)}
            >
              Reset
            </button>
          </span>
        </div>
      </section>

      <DiagnosticsSection />

      <div className="settings-actions">
        <button
          type="button"
          className="btn"
          disabled={isSaving || !hasLoadedSettings}
          onClick={() => void handleSave()}
        >
          {isSaving ? "Saving..." : "Save settings"}
        </button>
        {!hasLoadedSettings && (
          <button type="button" className="btn" disabled={isLoading} onClick={() => void loadSettings()}>
            {isLoading ? "Loading..." : "Retry loading settings"}
          </button>
        )}
        {savedMessage && (
          <span role="status" className="field-note">
            {savedMessage}
          </span>
        )}
      </div>
    </main>
  );
}
