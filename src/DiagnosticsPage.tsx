import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SessionHistoryEntry } from "./Activity";
import type { EnforcementHealth, IntegrationStatus, PendingClosure } from "./Settings";

type EnforcementAction = {
  key: string;
  appName: string;
  activityName: string;
  closedAt: number;
  path: string | null;
  title: string | null;
};

function formatTimestamp(unixSeconds: number) {
  return new Date(unixSeconds * 1000).toLocaleString();
}

export default function DiagnosticsPage() {
  const [health, setHealth] = useState<EnforcementHealth | null>(null);
  const [integration, setIntegration] = useState<IntegrationStatus | null>(null);
  const [history, setHistory] = useState<SessionHistoryEntry[]>([]);
  const [pending, setPending] = useState<PendingClosure[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const [healthResult, integrationResult, historyResult, pendingResult] =
        await Promise.all([
          invoke<EnforcementHealth>("get_enforcement_health"),
          invoke<IntegrationStatus>("get_integration_status"),
          invoke<SessionHistoryEntry[]>("get_session_history"),
          invoke<PendingClosure[]>("get_pending_closures"),
        ]);
      setHealth(healthResult);
      setIntegration(integrationResult);
      setHistory(historyResult);
      setPending(pendingResult);
    } catch (loadError) {
      setError(String(loadError));
    } finally {
      setIsLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const actions = useMemo<EnforcementAction[]>(() => {
    const collected: EnforcementAction[] = [];
    for (const entry of history) {
      entry.violations.forEach((violation, index) => {
        collected.push({
          key: `${entry.session_id}-${index}-${violation.closed_at}`,
          appName: violation.name,
          activityName: entry.activity_name,
          closedAt: violation.closed_at,
          path: violation.path ?? null,
          title: violation.title ?? null,
        });
      });
    }
    return collected.sort((first, second) => second.closedAt - first.closedAt).slice(0, 20);
  }, [history]);

  if (isLoading) {
    return (
      <main className="library diagnostics-page">
        <p className="loading">Checking system status...</p>
      </main>
    );
  }

  const lastConnection = integration?.last_connection_at
    ? formatTimestamp(integration.last_connection_at)
    : "Never";

  return (
    <main className="library diagnostics-page">
      <div className="lib-head">
        <h1>Diagnostics</h1>
        <button type="button" className="btn" onClick={() => void load()}>
          Refresh
        </button>
      </div>

      {error && (
        <p role="alert" className="callout alert">
          {error}
        </p>
      )}

      <section className="panel settings-panel">
        <h2>Enforcement</h2>
        <div className="diag-grid">
          <span>Status</span>
          <strong>{health?.healthy ? "Healthy" : health?.session_id ? "Not running" : "Idle"}</strong>
          <span>Session</span>
          <code>{health?.session_id ?? "None"}</code>
          <span>Error</span>
          <strong>{health?.error ?? "None"}</strong>
          <span>Apps awaiting close</span>
          <strong>{pending.length === 0 ? "None" : pending.map((app) => app.name).join(", ")}</strong>
        </div>
      </section>

      <section className="panel settings-panel">
        <h2>Browser guard</h2>
        {!integration ? (
          <p className="field-note">Integration status is unavailable.</p>
        ) : (
          <>
            <div className="diag-grid">
              <span>Native host</span>
              <strong>
                {integration.host_executable_present
                  ? integration.host_executable_path ?? "Present"
                  : "Missing"}
              </strong>
              <span>Chromium extension folder</span>
              <strong>{integration.extension_dir ?? "Not found"}</strong>
              <span>Firefox extension folder</span>
              <strong>{integration.firefox_extension_dir ?? "Not found"}</strong>
              <span>Registered extension IDs</span>
              <strong>
                {integration.registered_extension_ids.length > 0
                  ? integration.registered_extension_ids.join(", ")
                  : "None"}
              </strong>
              <span>Last extension connection</span>
              <strong>{lastConnection}</strong>
            </div>
            <div className="stats-table-wrap">
              <table className="stats-table">
                <thead>
                  <tr>
                    <th>Browser</th>
                    <th>Registration</th>
                    <th>Manifest</th>
                    <th>Host executable</th>
                  </tr>
                </thead>
                <tbody>
                  {integration.browsers.map((browser) => (
                    <tr key={browser.browser}>
                      <td>{browser.browser}</td>
                      <td>
                        <span className={browser.registered ? "badge ok" : "badge warn"}>
                          {browser.registered ? "Registered" : "Not registered"}
                        </span>
                      </td>
                      <td>{browser.manifest_valid ? "Valid" : "Missing or invalid"}</td>
                      <td>{browser.host_executable ? "Present" : "Missing"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </section>

      <section className="panel settings-panel">
        <h2>Recent enforcement actions</h2>
        {actions.length === 0 ? (
          <p className="field-note">No apps have been closed during a recorded session yet.</p>
        ) : (
          <ul className="session-list">
            {actions.map((action) => (
              <li key={action.key}>
                <div>
                  <b>{action.appName}</b>
                  <small>
                    {action.title ? `${action.title} · ` : ""}
                    closed during {action.activityName}
                  </small>
                </div>
                <span className="session-meta">{formatTimestamp(action.closedAt)}</span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </main>
  );
}
