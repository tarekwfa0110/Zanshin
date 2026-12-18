import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { ActiveSession, Activity } from "./Activity";

type EnforcementHealth = {
  session_id: string | null;
  healthy: boolean;
  error: string | null;
};

export function useActiveSession() {
  const [activeSession, setActiveSession] = useState<ActiveSession | null>(null);
  const [isConfirmingEnd, setIsConfirmingEnd] = useState(false);
  const [enforcementSupported, setEnforcementSupported] = useState(true);
  const [enforcementHealth, setEnforcementHealth] = useState<EnforcementHealth | null>(null);
  const [clock, setClock] = useState(() => Date.now());
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [isStarting, setIsStarting] = useState(false);

  useEffect(() => {
    let cancelled = false;
    invoke<ActiveSession | null>("get_active_session")
      .then((session) => {
        if (!cancelled) setActiveSession(session);
      })
      .catch((error: unknown) => {
        if (!cancelled) setSessionError(String(error));
      });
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
    };
    loadHealth();
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    const healthTimer = window.setInterval(loadHealth, 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.clearInterval(healthTimer);
    };
  }, []);

  const remainingSeconds = activeSession
    ? Math.max(0, activeSession.ends_at - Math.floor(clock / 1000))
    : 0;
  const remainingTime = `${Math.floor(remainingSeconds / 60)}:${String(remainingSeconds % 60).padStart(2, "0")}`;

  useEffect(() => {
    if (activeSession && remainingSeconds === 0) {
      invoke<ActiveSession | null>("get_active_session")
        .then((session) => {
          setActiveSession(session);
          // Expiry may reveal a successor session started by another window;
          // never carry an outstanding confirmation over to it.
          setIsConfirmingEnd(false);
        })
        .catch(() => {
          setActiveSession(null);
          setIsConfirmingEnd(false);
        });
    }
  }, [activeSession, remainingSeconds]);

  const startSession = async (activity: Activity): Promise<boolean> => {
    setSessionError(null);
    setIsStarting(true);
    try {
      const session = await invoke<ActiveSession>("start_session", { activity });
      setActiveSession(session);
      setIsConfirmingEnd(false);
      return true;
    } catch (error) {
      // A session may already be running (e.g. started in another window).
      // Refresh and show it instead of surfacing a confusing failure.
      try {
        const current = await invoke<ActiveSession | null>("get_active_session");
        if (current) {
          setActiveSession(current);
          setIsConfirmingEnd(false);
          return true;
        }
        setSessionError(String(error));
      } catch {
        setSessionError(String(error));
      }
      return false;
    } finally {
      setIsStarting(false);
    }
  };

  const endSession = async () => {
    if (!activeSession) return;
    const attemptedSessionId = activeSession.session_id;
    setSessionError(null);
    try {
      await invoke("end_session", { sessionId: attemptedSessionId });
      setActiveSession(null);
      setIsConfirmingEnd(false);
    } catch (error) {
      // The session may have ended or been replaced in another window.
      // Adopt the actual state and require a fresh confirmation for any successor.
      try {
        const current = await invoke<ActiveSession | null>("get_active_session");
        if (!current || current.session_id !== attemptedSessionId) {
          setActiveSession(current);
          setIsConfirmingEnd(false);
          return;
        }
        setSessionError(String(error));
      } catch {
        setSessionError(String(error));
      }
    }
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
    sessionError,
    isStarting,
    startSession,
    endSession,
  };
}
