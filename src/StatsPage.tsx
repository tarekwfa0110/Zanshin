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

const SESSION_GROUP_ORDER = ["Today", "Yesterday", "Last 7 days", "Last 30 days", "Older"] as const;

function startOfDayMs(ms: number): number {
  const date = new Date(ms);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

function sessionGroupLabel(unixSeconds: number, nowMs: number): string {
  const daysAgo = Math.round(
    (startOfDayMs(nowMs) - startOfDayMs(unixSeconds * 1000)) / 86_400_000,
  );
  if (daysAgo <= 0) return "Today";
  if (daysAgo === 1) return "Yesterday";
  if (daysAgo <= 7) return "Last 7 days";
  if (daysAgo <= 30) return "Last 30 days";
  return "Older";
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

  // Refresh the day bucket at local midnight so a long-lived page moves
  // sessions from "Today" to "Yesterday" without a data reload.
  const [todayStartMs, setTodayStartMs] = useState(() => startOfDayMs(Date.now()));
  useEffect(() => {
    const msUntilMidnight = todayStartMs + 86_400_000 - Date.now() + 50;
    const timer = window.setTimeout(
      () => setTodayStartMs(startOfDayMs(Date.now())),
      Math.max(0, msUntilMidnight),
    );
    return () => window.clearTimeout(timer);
  }, [todayStartMs]);

  const recentGroups = useMemo(() => {
    const nowMs = todayStartMs;
    const grouped = new Map<string, SessionHistoryEntry[]>();
    for (const entry of recent.slice(0, 30)) {
      const label = sessionGroupLabel(entry.started_at, nowMs);
      const group = grouped.get(label) ?? [];
      group.push(entry);
      grouped.set(label, group);
    }
    return SESSION_GROUP_ORDER.filter((label) => grouped.has(label)).map((label) => ({
      label,
      entries: grouped.get(label) ?? [],
    }));
  }, [recent, todayStartMs]);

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
            {recentGroups.map((group) => (
              <div key={group.label} className="session-group">
                <h3 className="session-group-title">
                  {group.label}
                  <span>{group.entries.length}</span>
                </h3>
                <ul className="session-list">
                  {group.entries.map((entry) => (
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
                      </div>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </section>
        </>
      )}
    </main>
  );
}
