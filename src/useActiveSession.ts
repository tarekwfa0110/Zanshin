import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { ActiveSession } from "./Activity";

export function useActiveSession() {
  const [activeSession, setActiveSession] = useState<ActiveSession | null>(null);
  const [isConfirmingEnd, setIsConfirmingEnd] = useState(false);
  const [enforcementSupported, setEnforcementSupported] = useState(true);
  const [clock, setClock] = useState(() => Date.now());
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [isStarting, setIsStarting] = useState(false);

  useEffect(() => {
    invoke<ActiveSession | null>("get_active_session")
      .then(setActiveSession)
      .catch((error: unknown) => setSessionError(String(error)));
    invoke<boolean>("enforcement_supported")
      .then(setEnforcementSupported)
      .catch(() => setEnforcementSupported(false));
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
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
          if (!session) setIsConfirmingEnd(false);
        })
        .catch(() => {
          setActiveSession(null);
          setIsConfirmingEnd(false);
        });
    }
  }, [activeSession, remainingSeconds]);

  const startSession = async (activityId: number): Promise<boolean> => {
    setSessionError(null);
    setIsStarting(true);
    try {
      const session = await invoke<ActiveSession>("start_session", { activityId });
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
    setSessionError(null);
    try {
      await invoke("end_session", { sessionId: activeSession.session_id });
      setActiveSession(null);
      setIsConfirmingEnd(false);
    } catch (error) {
      setSessionError(String(error));
    }
  };

  return {
    activeSession,
    isConfirmingEnd,
    setIsConfirmingEnd,
    enforcementSupported,
    remainingSeconds,
    remainingTime,
    sessionError,
    isStarting,
    startSession,
    endSession,
  };
}
