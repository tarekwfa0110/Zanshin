import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SessionHistoryEntry } from "./Activity";
import { formatAppName } from "./appName";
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

export default function DiagnosticsSection() {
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
    return collected.sort((first, second) => second.closedAt - first.closedAt).slice(0, 5);
  }, [history]);

  const lastConnection = integration?.last_connection_at
    ? formatTimestamp(integration.last_connection_at)
    : "Never";

  return (
    <section className="panel settings-panel" aria-label="Diagnostics">
      <div className="diag-head">
        <h2>Diagnostics</h2>
        <button type="button" className="btn btn-ghost" onClick={() => void load()} disabled={isLoading}>
          {isLoading ? "Checking…" : "Refresh"}
        </button>
      </div>
      {error && requestError(error)}
      <p className="field-note">
        {health?.healthy
          ? "Enforcement is running."
          : health?.session_id
            ? "Enforcement isn't running."
            : "No session is running right now."}{" "}
        {health?.error ? `(${health.error})` : ""}
      </p>
      {pending.length > 0 && (
        <p className="field-note diag-pending">
          Closing soon: {pending.map((app) => formatAppName(app.name)).join(", ")}
        </p>
      )}
      <div className="diag-grid">
        <span>Extension connected</span>
        <strong>{integration?.last_connection_extension_id ? `Yes — last seen ${lastConnection}` : "Not yet"}</strong>
        <span>Browsers registered</span>
        <strong>
          {integration
            ? integration.browsers
                .filter((browser) => browser.registered && browser.manifest_valid)
                .map((browser) => browser.browser)
                .join(", ") || "None yet"
            : "…"}
        </strong>
      </div>
      <details className="onboarding-more">
        <summary>Technical details</summary>
        <div className="diag-grid">
          <span>Session</span>
          <code>{health?.session_id ?? "None"}</code>
          <span>Native host</span>
          <strong>
            {integration?.host_executable_present
              ? integration.host_executable_path ?? "Present"
              : "Missing"}
          </strong>
          <span>Extension folders</span>
          <strong>
            Chromium: {integration?.extension_dir ?? "not found"}
            <br />
            Firefox: {integration?.firefox_extension_dir ?? "not found"}
          </strong>
          <span>Registered IDs</span>
          <strong>
            {integration && integration.registered_extension_ids.length > 0
              ? integration.registered_extension_ids.join(", ")
              : "None"}
          </strong>
        </div>
        <div className="stats-table-wrap">
          <table className="stats-table">
            <thead>
              <tr>
                <th>Browser</th>
                <th>Registered</th>
                <th>Manifest valid</th>
              </tr>
            </thead>
            <tbody>
              {integration?.browsers.map((browser) => (
                <tr key={browser.browser}>
                  <td>{browser.browser}</td>
                  <td>
                    <span className={browser.registered ? "badge ok" : "badge warn"}>
                      {browser.registered ? "Yes" : "No"}
                    </span>
                  </td>
                  <td>{browser.manifest_valid ? "Yes" : "No"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
      <details className="onboarding-more">
        <summary>Recently closed apps{actions.length > 0 ? ` (${actions.length})` : ""}</summary>
        {actions.length === 0 ? (
          <p className="field-note">Nothing yet.</p>
        ) : (
          <ul className="session-list">
            {actions.map((action) => (
              <li key={action.key}>
                <div>
                  <b>{action.appName}</b>
                  <small>
                    {action.title ? `${action.title} · ` : ""}
                    during {action.activityName}
                  </small>
                </div>
                <span className="session-meta">{formatTimestamp(action.closedAt)}</span>
              </li>
            ))}
          </ul>
        )}
      </details>
    </section>
  );
}

function requestError(message: string) {
  return (
    <p role="alert" className="callout alert">
      {message}
    </p>
  );
}
