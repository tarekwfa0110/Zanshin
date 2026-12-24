import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DEFAULT_SETTINGS, type Settings } from "./Settings";

type SettingsPageProps = {
  onOpenOnboarding: () => void;
};

export default function SettingsPage({ onOpenOnboarding }: SettingsPageProps) {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [isLoading, setIsLoading] = useState(true);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedMessage, setSavedMessage] = useState<string | null>(null);
  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [autostartAvailable, setAutostartAvailable] = useState(true);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [protectedDraft, setProtectedDraft] = useState("");

  useEffect(() => {
    let cancelled = false;
    invoke<Settings>("get_settings")
      .then((loaded) => {
        if (cancelled) return;
        setSettings(loaded);
        setProtectedDraft(loaded.extra_protected_apps.join(", "));
      })
      .catch((loadError: unknown) => {
        if (!cancelled) setError(String(loadError));
      })
      .finally(() => {
        if (!cancelled) setIsLoading(false);
      });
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

  const handleSave = async () => {
    setError(null);
    setSavedMessage(null);
    setIsSaving(true);
    const protectedApps = protectedDraft
      .split(/[,\n]/)
      .map((entry) => entry.trim())
      .filter(Boolean);
    try {
      const saved = await invoke<Settings>("update_settings", {
        settings: { ...settings, extra_protected_apps: protectedApps },
      });
      setSettings(saved);
      setProtectedDraft(saved.extra_protected_apps.join(", "));
      setSavedMessage("Settings saved.");
    } catch (saveError) {
      setError(String(saveError));
    } finally {
      setIsSaving(false);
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
            <b>Browser carrier exemption</b>
            <small>
              Keep validly signed Chrome and Edge open when the activity allows websites so Focus
              Guard can restrict destinations inside them.
            </small>
          </span>
          <input
            type="checkbox"
            checked={settings.browser_exemption_enabled}
            onChange={(event) => update("browser_exemption_enabled", event.target.checked)}
          />
        </label>
        <label className="field-row">
          <span>
            <b>Extra protected apps</b>
            <small>
              Comma-separated executable names that enforcement must never close (for example
              obs64.exe).
            </small>
          </span>
          <input
            type="text"
            value={protectedDraft}
            placeholder="obs64.exe, spotify.exe"
            onChange={(event) => {
              setSavedMessage(null);
              setProtectedDraft(event.target.value);
            }}
          />
        </label>
        <label className="field-row">
          <span>
            <b>Auto-reopen closed apps</b>
            <small>Automatically restore apps Zanshin closed as soon as the session ends.</small>
          </span>
          <input
            type="checkbox"
            checked={settings.auto_reopen_closed_apps}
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
      </section>

      <section className="panel settings-panel" aria-label="Startup settings">
        <h2>Startup and browser guard</h2>
        <div className="field-row">
          <span>
            <b>Launch at sign-in</b>
            <small>Start Zanshin minimized in the tray when you sign in to Windows.</small>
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

      <div className="settings-actions">
        <button type="button" className="btn" disabled={isSaving} onClick={() => void handleSave()}>
          {isSaving ? "Saving..." : "Save settings"}
        </button>
        {savedMessage && (
          <span role="status" className="field-note">
            {savedMessage}
          </span>
        )}
      </div>
    </main>
  );
}
