import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SessionHistoryEntry } from "./Activity";

type ActivityStats = {
  activityId: number;
  name: string;
  lastStartedAt: number;
  sessions: number;
  completed: number;
  focusMinutes: number;
  violations: number;
};

function sessionSeconds(entry: SessionHistoryEntry) {
  return Math.max(0, entry.ended_at - entry.started_at);
}

function formatDuration(minutes: number) {
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} min`;
}

function formatDate(unixSeconds: number) {
  return new Date(unixSeconds * 1000).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export default function StatsPage() {
  const [history, setHistory] = useState<SessionHistoryEntry[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    invoke<SessionHistoryEntry[]>("get_session_history")
      .then((entries) => {
        if (!cancelled) setHistory(entries);
      })
      .catch((loadError: unknown) => {
        if (!cancelled) setError(String(loadError));
      })
      .finally(() => {
        if (!cancelled) setIsLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const summary = useMemo(() => {
    const totalSeconds = history.reduce((sum, entry) => sum + sessionSeconds(entry), 0);
    const completed = history.filter((entry) => entry.completed).length;
    const violations = history.reduce((sum, entry) => sum + entry.violations.length, 0);
    const byActivity = new Map<number, ActivityStats>();
    for (const entry of history) {
      const current = byActivity.get(entry.activity_id) ?? {
        activityId: entry.activity_id,
        name: entry.activity_name,
        lastStartedAt: entry.started_at,
        sessions: 0,
        completed: 0,
        focusMinutes: 0,
        violations: 0,
      };
      if (entry.started_at >= current.lastStartedAt) {
        current.lastStartedAt = entry.started_at;
        current.name = entry.activity_name;
      }
      current.sessions += 1;
      if (entry.completed) current.completed += 1;
      current.focusMinutes += Math.round(sessionSeconds(entry) / 60);
      current.violations += entry.violations.length;
      byActivity.set(entry.activity_id, current);
    }
    const activityRows = [...byActivity.values()].sort(
      (first, second) =>
        second.focusMinutes - first.focusMinutes ||
        second.sessions - first.sessions ||
        first.name.localeCompare(second.name),
    );
    return {
      totalMinutes: Math.round(totalSeconds / 60),
      completed,
      violations,
      activityRows,
    };
  }, [history]);

  const recent = useMemo(
    () =>
      [...history].sort(
        (first, second) =>
          second.started_at - first.started_at ||
          second.session_id.localeCompare(first.session_id),
      ),
    [history],
  );

  return (
    <main className="library stats-page">
      <div className="lib-head">
        <h1>History &amp; stats</h1>
      </div>

      {isLoading ? (
        <p className="loading">Loading session history...</p>
      ) : error ? (
        <p role="alert" className="callout alert">
          Couldn&apos;t load session history: {error}
        </p>
      ) : history.length === 0 ? (
        <div className="empty-home">
          <h2>No sessions yet</h2>
          <p>Finish or end your first focus session and its stats will appear here.</p>
        </div>
      ) : (
        <>
          <div className="stat-cards">
            <div className="stat-card">
              <small>Focus time</small>
              <b>{formatDuration(summary.totalMinutes)}</b>
            </div>
            <div className="stat-card">
              <small>Sessions</small>
              <b>{history.length}</b>
            </div>
            <div className="stat-card">
              <small>Completed</small>
              <b>
                {summary.completed} / {history.length}
              </b>
            </div>
            <div className="stat-card">
              <small>Apps closed</small>
              <b>{summary.violations}</b>
            </div>
          </div>

          <section className="panel settings-panel">
            <h2>By activity</h2>
            <div className="stats-table-wrap">
              <table className="stats-table">
                <thead>
                  <tr>
                    <th>Activity</th>
                    <th>Sessions</th>
                    <th>Completed</th>
                    <th>Focus time</th>
                    <th>Apps closed</th>
                  </tr>
                </thead>
                <tbody>
                  {summary.activityRows.map((row) => (
                    <tr key={row.activityId}>
                      <td>{row.name}</td>
                      <td>{row.sessions}</td>
                      <td>
                        {row.completed} / {row.sessions}
                      </td>
                      <td>{formatDuration(row.focusMinutes)}</td>
                      <td>{row.violations}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>

          <section className="panel settings-panel">
            <h2>Recent sessions</h2>
            <ul className="session-list">
              {recent.slice(0, 30).map((entry) => (
                <li key={entry.session_id}>
                  <div>
                    <b>{entry.activity_name}</b>
                    <small>{formatDate(entry.started_at)}</small>
                  </div>
                  <div className="session-meta">
                    <span>{formatDuration(Math.round(sessionSeconds(entry) / 60))}</span>
                    <span className={entry.completed ? "badge ok" : "badge warn"}>
                      {entry.completed ? "Completed" : "Ended early"}
                    </span>
                    {entry.violations.length > 0 && (
                      <span className="badge">
                        {entry.violations.length}{" "}
                        {entry.violations.length === 1 ? "app closed" : "apps closed"}
                      </span>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          </section>
        </>
      )}
    </main>
  );
}
