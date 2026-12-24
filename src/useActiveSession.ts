import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type {
  ActiveSession,
  Activity,
  ClosedApp,
  ClosedAppsBatch,
  ReopenOutcome,
} from "./Activity";

type EnforcementHealth = {
  session_id: string | null;
  healthy: boolean;
  error: string | null;
};

export type PendingClosure = {
  name: string;
  expires_at: number;
};

export function useActiveSession() {
  const [activeSession, setActiveSession] = useState<ActiveSession | null>(null);
  const [isConfirmingEnd, setIsConfirmingEnd] = useState(false);
  const [enforcementSupported, setEnforcementSupported] = useState(true);
  const [enforcementHealth, setEnforcementHealth] = useState<EnforcementHealth | null>(null);
  const [clock, setClock] = useState(() => Date.now());
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [closedApps, setClosedApps] = useState<ClosedApp[]>([]);
  const [pendingClosures, setPendingClosures] = useState<PendingClosure[]>([]);
  const [isStarting, setIsStarting] = useState(false);
  const [isUpdatingSession, setIsUpdatingSession] = useState(false);
  const sessionRevisionRef = useRef(0);
  const updateRequestRef = useRef(0);

  useEffect(() => {
    let cancelled = false;
    const loadSession = () => {
      const revision = sessionRevisionRef.current;
      invoke<ActiveSession | null>("get_active_session")
        .then((session) => {
          if (cancelled || sessionRevisionRef.current !== revision) return;
          setActiveSession((current) => {
            if (session === null || current === null || current.session_id !== session.session_id) {
              // Session ended, was replaced, or started elsewhere: never carry
              // an outstanding end confirmation over to a different session.
              setIsConfirmingEnd(false);
            }
            return session;
          });
        })
        .catch(() => {
          // Keep the current view; the next poll or user action retries.
        });
    };
    loadSession();
    invoke<boolean>("enforcement_supported")
      .then((supported) => {
        if (!cancelled) setEnforcementSupported(supported);
      })
      .catch(() => {
        if (!cancelled) setEnforcementSupported(false);
      });
    const loadHealth = () => {
      invoke<EnforcementHealth>("get_enforcement_health")
        .then((health) => {
          if (!cancelled) setEnforcementHealth(health);
        })
        .catch(() => {
          if (!cancelled) setEnforcementHealth(null);
        });
      invoke<PendingClosure[]>("get_pending_closures")
        .then((pending) => {
          if (!cancelled) setPendingClosures(pending);
        })
        .catch(() => {
          if (!cancelled) setPendingClosures([]);
        });
    };
    loadHealth();
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    const healthTimer = window.setInterval(() => {
      loadHealth();
      // Pick up session changes made from the tray or another window
      // (auto-resumed breaks, extensions, pause toggles, expiry).
      loadSession();
    }, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.clearInterval(healthTimer);
    };
  }, []);

  const nowSeconds = Math.floor(clock / 1000);
  const remainingSeconds = activeSession
    ? activeSession.paused_at !== null
      ? Math.max(0, activeSession.ends_at - activeSession.paused_at)
      : Math.max(0, activeSession.ends_at - nowSeconds)
    : 0;
  const breakRemainingSeconds =
    activeSession?.paused_until != null
      ? Math.max(0, activeSession.paused_until - nowSeconds)
      : null;
  const remainingTime = `${Math.floor(remainingSeconds / 60)}:${String(remainingSeconds % 60).padStart(2, "0")}`;

  useEffect(() => {
    if (!activeSession || activeSession.paused_at !== null || remainingSeconds !== 0) return;
    let cancelled = false;
    let retryTimer: number | undefined;
    const refresh = () => {
      const revision = sessionRevisionRef.current;
      invoke<ActiveSession | null>("get_active_session")
        .then((session) => {
          if (cancelled || sessionRevisionRef.current !== revision) return;
          setActiveSession(session);
          // Expiry may reveal a successor session started by another window;
          // never carry an outstanding confirmation over to it.
          setIsConfirmingEnd(false);
          setSessionError(null);
        })
        .catch((error: unknown) => {
          if (cancelled || sessionRevisionRef.current !== revision) return;
          // Keep the running session visible and retry; only a successful
          // response establishes whether it ended or was replaced.
          setSessionError(String(error));
          retryTimer = window.setTimeout(refresh, 2000);
        });
    };
    refresh();
    return () => {
      cancelled = true;
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    };
  }, [activeSession, remainingSeconds]);

  const startSession = async (activity: Activity): Promise<boolean> => {
    const revision = ++sessionRevisionRef.current;
    updateRequestRef.current += 1;
    setIsUpdatingSession(false);
    setSessionError(null);
    setIsStarting(true);
    try {
      const session = await invoke<ActiveSession>("start_session", { activity });
      if (sessionRevisionRef.current === revision) {
        setActiveSession(session);
        setIsConfirmingEnd(false);
      }
      return true;
    } catch (error) {
      // A session may already be running (e.g. started in another window).
      // Refresh and show it instead of surfacing a confusing failure.
      try {
        const current = await invoke<ActiveSession | null>("get_active_session");
        if (sessionRevisionRef.current !== revision) return false;
        if (current) {
          setActiveSession(current);
          setIsConfirmingEnd(false);
          return true;
        }
        setSessionError(String(error));
      } catch {
        if (sessionRevisionRef.current === revision) {
          setSessionError(String(error));
        }
      }
      return false;
    } finally {
      if (sessionRevisionRef.current === revision) {
        setIsStarting(false);
      }
    }
  };

  const endSession = async () => {
    const attemptedSessionId = activeSession?.session_id;
    const revision = ++sessionRevisionRef.current;
    updateRequestRef.current += 1;
    setIsUpdatingSession(false);
    if (!attemptedSessionId) return;
    setSessionError(null);
    try {
      await invoke("end_session", { sessionId: attemptedSessionId });
      if (sessionRevisionRef.current === revision) {
        setActiveSession(null);
        setIsConfirmingEnd(false);
      }
    } catch (error) {
      // The session may have ended or been replaced in another window.
      // Adopt the actual state and require a fresh confirmation for any successor.
      try {
        const current = await invoke<ActiveSession | null>("get_active_session");
        if (sessionRevisionRef.current !== revision) return;
        if (!current || current.session_id !== attemptedSessionId) {
          setActiveSession(current);
          setIsConfirmingEnd(false);
          return;
        }
        setSessionError(String(error));
      } catch {
        if (sessionRevisionRef.current === revision) {
          setSessionError(String(error));
        }
      }
    }
  };

  const runSessionAction = async (
    command: "pause_session" | "resume_session" | "extend_session",
    args: { breakMinutes?: number | null; minutes?: number },
  ) => {
    if (!activeSession) return;
    const attemptedSessionId = activeSession.session_id;
    const revision = ++sessionRevisionRef.current;
    const updateToken = ++updateRequestRef.current;
    setSessionError(null);
    setIsUpdatingSession(true);
    try {
      const session = await invoke<ActiveSession>(command, {
        sessionId: attemptedSessionId,
        ...args,
      });
      if (sessionRevisionRef.current === revision) {
        setActiveSession(session);
        setIsConfirmingEnd(false);
      }
    } catch (error) {
      // Adopt the actual session state; a stale pause/extend must not hide
      // that the session ended or was replaced elsewhere.
      try {
        const current = await invoke<ActiveSession | null>("get_active_session");
        if (sessionRevisionRef.current !== revision) return;
        if (!current || current.session_id !== attemptedSessionId) {
          setActiveSession(current);
          setIsConfirmingEnd(false);
          return;
        }
        setActiveSession(current);
        setSessionError(String(error));
      } catch {
        if (sessionRevisionRef.current === revision) {
          setSessionError(String(error));
        }
      }
    } finally {
      if (updateRequestRef.current === updateToken) {
        setIsUpdatingSession(false);
      }
    }
  };

  const pauseSession = useCallback(
    (breakMinutes?: number) =>
      runSessionAction("pause_session", { breakMinutes: breakMinutes ?? null }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [activeSession],
  );
  const resumeSession = useCallback(
    () => runSessionAction("resume_session", {}),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [activeSession],
  );
  const extendSession = useCallback(
    (minutes: number) => runSessionAction("extend_session", { minutes }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [activeSession],
  );

  // While no session is active, poll the retained recovery list: the
  // monitor may publish it after the UI noticed the session ended, and
  // the backend keeps it until the user acts on this exact batch.
  const [closedBatchId, setClosedBatchId] = useState(0);
  const applyClosedBatch = (batch: ClosedAppsBatch) => {
    setClosedBatchId(batch.batch_id);
    setClosedApps(batch.apps);
  };
  const fetchClosedApps = () =>
    invoke<ClosedAppsBatch>("get_closed_apps")
      .then(applyClosedBatch)
      .catch(() => {});

  useEffect(() => {
    if (activeSession) return;
    void fetchClosedApps();
    const timer = window.setInterval(() => void fetchClosedApps(), 2000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSession]);

  const reopenClosedApps = async () => {
    try {
      const outcome = await invoke<ReopenOutcome>("reopen_closed_apps", {
        batchId: closedBatchId,
      });
      // Apply the backend's merged snapshot so the displayed list and the
      // batch id always describe the same version, including any entries
      // that failed to relaunch.
      applyClosedBatch({ batch_id: outcome.batch_id, apps: outcome.apps });
    } catch {
      // The displayed batch changed underneath us; adopt the current one.
      await fetchClosedApps();
    }
  };

  const dismissClosedApps = async () => {
    try {
      await invoke("dismiss_closed_apps", { batchId: closedBatchId });
    } catch {
      // The displayed batch changed underneath us; adopt the current one.
    }
    await fetchClosedApps();
  };

  const healthForActiveSession =
    activeSession && enforcementHealth?.session_id === activeSession.session_id
      ? enforcementHealth
      : null;
  const enforcementHealthy = healthForActiveSession?.healthy === true;
  const enforcementError = healthForActiveSession?.error ?? null;

  return {
    activeSession,
    isConfirmingEnd,
    setIsConfirmingEnd,
    enforcementSupported,
    enforcementHealthy,
    enforcementError,
    remainingSeconds,
    remainingTime,
    breakRemainingSeconds,
    sessionError,
    isStarting,
    isUpdatingSession,
    closedApps,
    pendingClosures,
    reopenClosedApps,
    dismissClosedApps,
    startSession,
    endSession,
    pauseSession,
    resumeSession,
    extendSession,
  };
}
