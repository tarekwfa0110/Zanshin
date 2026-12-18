import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./App.css";
import FormModal from "./FormModal";
import type { Activity } from "./Activity";
import { Link } from "react-router-dom";
import SessionControls from "./SessionControls";
import { useActiveSession } from "./useActiveSession";

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function getFocusableElements(container: HTMLElement) {
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
}

function parseTypicalTimeToMinutes(value: string) {
  const [hoursText, minutesText] = value.split(":");
  const hours = Number(hoursText);
  const minutes = Number(minutesText);

  if (
    Number.isNaN(hours) ||
    Number.isNaN(minutes) ||
    hours < 0 ||
    hours > 23 ||
    minutes < 0 ||
    minutes > 59
  ) {
    return null;
  }

  return hours * 60 + minutes;
}

function scoreActivity(activity: Activity) {
  const now = new Date();
  const currentMinutes = now.getHours() * 60 + now.getMinutes();
  const typicalMinutes = parseTypicalTimeToMinutes(activity.typical_time);

  const timeDistance =
    typicalMinutes === null ? 720 : Math.abs(typicalMinutes - currentMinutes);
  const wrappedTimeDistance = Math.min(timeDistance, 1440 - timeDistance);
  const timeScore = Math.max(0, 720 - wrappedTimeDistance);
  const durationScore = Math.max(0, 180 - activity.duration_minutes);

  return timeScore + durationScore;
}

function App() {
  const [activities, setActivities] = useState<Activity[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [isModalOpen, setIsModalOpen] = useState(false);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [prepActivity, setPrepActivity] = useState<Activity | null>(null);
  const prepDialogRef = useRef<HTMLDivElement>(null);
  const prepTriggerRef = useRef<HTMLButtonElement | null>(null);
  const {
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
  } = useActiveSession();

  const isPrepOpen = prepActivity !== null;

  useEffect(() => {
    if (!isPrepOpen) return;
    const dialog = prepDialogRef.current;
    if (!dialog) return;
    dialog.focus();
    const trigger = prepTriggerRef.current;
    return () => {
      if (trigger?.isConnected) trigger.focus();
    };
  }, [isPrepOpen]);

  useEffect(() => {
    invoke<Activity[]>("get_activities")
      .then(setActivities)
      .catch((error: unknown) => setLoadError(String(error)))
      .finally(() => setIsLoading(false));
  }, []);

  const featuredActivities = useMemo(
    () =>
      [...activities]
        .sort((first, second) => scoreActivity(second) - scoreActivity(first))
        .slice(0, 3),
    [activities],
  );

  const handleAddNewActivity = async (data: Omit<Activity, "id">) => {
    try {
      setIsSubmitting(true);
      setSubmitError(null);
      const created = await invoke<Activity>("add_activity", { activity: data });
      setActivities((current) => [...current, created]);
      setIsModalOpen(false);
    } catch (error) {
      setSubmitError(String(error));
    } finally {
      setIsSubmitting(false);
    }
  };

  const handleStartSession = async (activity: Activity) => {
    if (await startSession(activity)) {
      setPrepActivity(null);
      return;
    }
    // The activity may have changed or been deleted in another window.
    // Refresh so the user explicitly reviews the current details before retrying.
    try {
      const latest = await invoke<Activity[]>("get_activities");
      setActivities(latest);
      setPrepActivity((current) =>
        current && current.id === activity.id
          ? (latest.find((candidate) => candidate.id === activity.id) ?? null)
          : current,
      );
    } catch (error) {
      setLoadError(String(error));
    }
  };

  const totalSeconds = activeSession
    ? Math.max(1, activeSession.ends_at - activeSession.started_at)
    : 1;
  const progressPercent = activeSession
    ? Math.min(100, Math.max(0, Math.round(((totalSeconds - remainingSeconds) / totalSeconds) * 100)))
    : 0;

  return (
    <main className="mx-auto flex min-h-screen max-w-5xl flex-col justify-center px-4 py-10 sm:px-6 lg:px-8">
      {loadError && (
        <p role="alert" className="mb-4 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          Couldn't load activities: {loadError}
        </p>
      )}
      {sessionError && !prepActivity && (
        <p role="alert" className="mb-4 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          {sessionError}
        </p>
      )}

      {activeSession ? (
        <section
          className="rounded-3xl border border-blue-200 bg-white p-8 shadow-sm dark:border-blue-900/60 dark:bg-slate-900"
          aria-live="polite"
        >
          <div className="flex flex-col gap-6 sm:flex-row sm:items-start sm:justify-between">
            <div className="min-w-0">
              <p className="text-xs font-semibold uppercase tracking-[0.2em] text-blue-600 dark:text-blue-300">
                Focus session active
              </p>
              <h1 className="mt-2 text-3xl font-bold tracking-tight text-slate-900 dark:text-slate-100">
                {activeSession.activity.name}
              </h1>
              <p className="mt-6 font-mono text-6xl font-semibold tabular-nums text-slate-900 dark:text-slate-100">
                {remainingTime}
              </p>
              <div className="mt-4 h-2 w-full max-w-md overflow-hidden rounded-full bg-slate-100 dark:bg-slate-800">
                <div
                  className="h-full rounded-full bg-blue-600"
                  style={{ width: `${progressPercent}%` }}
                />
              </div>
              {enforcementSupported ? (
                enforcementHealthy ? (
                  <p className="mt-3 text-sm text-slate-600 dark:text-slate-300">
                    Apps outside this activity&apos;s allowed list are closed until the session ends.
                  </p>
                ) : enforcementError ? (
                  <p
                    role="alert"
                    className="mt-3 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200"
                  >
                    App blocking isn&apos;t running: {enforcementError} The timer continues; apps are
                    not being blocked.
                  </p>
                ) : (
                  <p className="mt-3 text-sm text-slate-600 dark:text-slate-300">
                    Starting app blocking...
                  </p>
                )
              ) : (
                <p className="mt-3 text-sm text-slate-600 dark:text-slate-300">
                  Timer-only session: app blocking isn&apos;t available on this platform.
                </p>
              )}
              <div className="mt-4 flex flex-wrap gap-2">
                {activeSession.activity.allowed_apps.length > 0 ? (
                  activeSession.activity.allowed_apps.map((app) => (
                    <span
                      key={app}
                      className="rounded-full bg-slate-100 px-3 py-1 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {app}
                    </span>
                  ))
                ) : (
                  <span className="text-xs text-amber-700 dark:text-amber-300">
                    No apps allowed — every visible app will be closed.
                  </span>
                )}
              </div>
            </div>
            <SessionControls
              isConfirmingEnd={isConfirmingEnd}
              onRequestEnd={() => setIsConfirmingEnd(true)}
              onCancelEnd={() => setIsConfirmingEnd(false)}
              onConfirmEnd={() => void endSession()}
            />
          </div>
        </section>
      ) : (
        <>
          <div className="mb-8 text-center">
            <p className="mb-2 text-xs font-semibold uppercase tracking-[0.2em] text-blue-600 dark:text-blue-300">
              Zanshin
            </p>
            <h1 className="text-3xl font-bold tracking-tight text-slate-900 dark:text-slate-100 sm:text-4xl">
              What will you focus on?
            </h1>
            <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
              Pick one of your recommended activities to start a focus session.
            </p>
          </div>

          {isLoading ? (
            <p className="text-center text-sm text-slate-500">Loading activities...</p>
          ) : activities.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-slate-300 bg-white/80 px-6 py-12 text-center shadow-sm dark:border-slate-700 dark:bg-slate-900/60">
              <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
                No activities yet
              </h2>
              <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
                Create your first activity to start focusing.
              </p>
              <button
                type="button"
                onClick={() => {
                  setSubmitError(null);
                  setIsModalOpen(true);
                }}
                className="mt-4 inline-flex items-center justify-center rounded-full bg-slate-900 px-5 py-2.5 text-sm font-medium text-white shadow-sm transition hover:bg-slate-800 dark:bg-blue-500 dark:text-slate-950 dark:hover:bg-blue-400"
              >
                Add new activity
              </button>
            </div>
          ) : (
            <section className="grid gap-4 md:grid-cols-3">
              {featuredActivities.map((activity) => (
                <button
                  key={activity.id}
                  type="button"
                  onClick={(event) => {
                    prepTriggerRef.current = event.currentTarget;
                    setPrepActivity(activity);
                  }}
                  className="group flex flex-col items-start rounded-2xl border border-slate-200 bg-white p-6 text-left shadow-sm transition hover:-translate-y-0.5 hover:border-blue-400 hover:shadow-md focus:outline-none focus-visible:ring-2 focus-visible:ring-blue-500 dark:border-slate-700 dark:bg-slate-900 dark:hover:border-blue-500"
                >
                  <div className="flex w-full items-start justify-between gap-3">
                    <h2 className="text-xl font-semibold text-slate-900 dark:text-slate-100">
                      {activity.name}
                    </h2>
                    <span className="rounded-full bg-blue-50 px-3 py-1 text-xs font-semibold text-blue-700 dark:bg-blue-500/15 dark:text-blue-300">
                      {activity.duration_minutes} min
                    </span>
                  </div>
                  <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
                    Usual time: {activity.typical_time}
                  </p>
                  <div className="mt-4 flex flex-wrap items-center gap-2">
                    {activity.allowed_apps.length > 0 ? (
                      <>
                        {activity.allowed_apps.slice(0, 3).map((app) => (
                          <span
                            key={app}
                            className="rounded-full bg-slate-100 px-2.5 py-0.5 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200"
                          >
                            {app}
                          </span>
                        ))}
                        {activity.allowed_apps.length > 3 && (
                          <span className="text-xs text-slate-500 dark:text-slate-400">
                            +{activity.allowed_apps.length - 3}
                          </span>
                        )}
                      </>
                    ) : (
                      <span className="text-xs text-amber-700 dark:text-amber-300">
                        No apps allowed
                      </span>
                    )}
                  </div>
                  <span className="mt-6 inline-flex items-center gap-1 text-sm font-medium text-blue-600 dark:text-blue-300">
                    Choose <span aria-hidden="true">→</span>
                  </span>
                </button>
              ))}
              {activities.length < 3 && (
                <button
                  type="button"
                  onClick={() => {
                    setSubmitError(null);
                    setIsModalOpen(true);
                  }}
                  className="flex min-h-40 flex-col items-center justify-center gap-1 rounded-2xl border border-dashed border-slate-300 bg-white/60 p-6 text-sm font-medium text-slate-600 transition hover:border-blue-400 hover:text-blue-600 dark:border-slate-700 dark:bg-slate-900/40 dark:text-slate-300 dark:hover:border-blue-500 dark:hover:text-blue-300"
                >
                  <span aria-hidden="true" className="text-2xl leading-none">
                    +
                  </span>
                  Add another activity
                </button>
              )}
            </section>
          )}
        </>
      )}

      <div className="mt-8 flex flex-col gap-3 sm:flex-row sm:justify-center">
        <Link
          to="/all-activities"
          className="inline-flex items-center justify-center rounded-full border border-slate-300 bg-white px-5 py-2.5 text-sm font-medium text-slate-700 shadow-sm transition hover:border-slate-400 hover:text-slate-900 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100 dark:hover:border-slate-600 dark:hover:text-white"
        >
          Manage activities
        </Link>
        {activities.length > 0 && (
          <button
            type="button"
            onClick={() => {
              setSubmitError(null);
              setIsModalOpen(true);
            }}
            className="inline-flex items-center justify-center rounded-full bg-slate-900 px-5 py-2.5 text-sm font-medium text-white shadow-sm transition hover:bg-slate-800 dark:bg-blue-500 dark:text-slate-950 dark:hover:bg-blue-400"
          >
            Add new activity
          </button>
        )}
      </div>

      {prepActivity && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 px-4 py-6 backdrop-blur-sm"
          onKeyDown={(event) => {
            if (event.key === "Escape" && !isStarting) {
              setPrepActivity(null);
              return;
            }
            if (event.key !== "Tab") return;
            const dialog = prepDialogRef.current;
            if (!dialog) return;
            const focusable = getFocusableElements(dialog);
            if (focusable.length === 0) {
              event.preventDefault();
              dialog.focus();
              return;
            }
            const first = focusable[0];
            const last = focusable[focusable.length - 1];
            const active = document.activeElement;
            if (event.shiftKey) {
              if (active === first || active === dialog || !dialog.contains(active)) {
                event.preventDefault();
                last.focus();
              }
            } else if (active === dialog || active === last || !dialog.contains(active)) {
              event.preventDefault();
              first.focus();
            }
          }}
          tabIndex={-1}
        >
          <div
            ref={prepDialogRef}
            role="dialog"
            aria-modal="true"
            aria-label={`Start ${prepActivity.name} focus session`}
            tabIndex={-1}
            className="w-full max-w-lg rounded-3xl border border-slate-200 bg-white p-6 shadow-2xl outline-none dark:border-slate-700 dark:bg-slate-900"
          >
            <p className="text-xs font-semibold uppercase tracking-[0.2em] text-blue-600 dark:text-blue-300">
              Focus session
            </p>
            <h2 className="mt-2 text-2xl font-semibold text-slate-900 dark:text-slate-100">
              {prepActivity.name}
            </h2>
            <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
              {prepActivity.duration_minutes} minutes · usual time {prepActivity.typical_time}
            </p>

            <div className="mt-5">
              <h3 className="text-sm font-medium text-slate-700 dark:text-slate-200">
                Allowed apps
              </h3>
              <div className="mt-2 flex flex-wrap gap-2">
                {prepActivity.allowed_apps.length > 0 ? (
                  prepActivity.allowed_apps.map((app) => (
                    <span
                      key={app}
                      className="rounded-full bg-slate-100 px-3 py-1 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {app}
                    </span>
                  ))
                ) : (
                  <span className="text-sm text-slate-500 dark:text-slate-400">None</span>
                )}
              </div>
              <p className="mt-3 text-xs text-slate-500 dark:text-slate-400">
                {enforcementSupported
                  ? "Apps outside this list will be closed while the session runs. Save your work before starting."
                  : "This session will only run a timer; app blocking isn't available on this platform."}
              </p>
            </div>

            {prepActivity.allowed_apps.length === 0 && enforcementSupported && (
              <p className="mt-4 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200">
                No apps are allowed — every visible app will be closed when the session starts.
              </p>
            )}

            {sessionError && (
              <p
                role="alert"
                className="mt-4 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700 dark:border-red-900/60 dark:bg-red-950/40 dark:text-red-200"
              >
                {sessionError}
              </p>
            )}

            <div className="mt-6 flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
              <button
                type="button"
                disabled={isStarting}
                onClick={() => setPrepActivity(null)}
                className="inline-flex items-center justify-center rounded-full border border-slate-300 px-4 py-2.5 text-sm font-medium text-slate-700 transition hover:border-slate-400 hover:text-slate-900 disabled:cursor-not-allowed disabled:opacity-60 dark:border-slate-700 dark:text-slate-200 dark:hover:border-slate-600 dark:hover:text-white"
              >
                Choose another
              </button>
              <button
                type="button"
                disabled={isStarting}
                onClick={() => void handleStartSession(prepActivity)}
                className="inline-flex items-center justify-center rounded-full bg-blue-600 px-4 py-2.5 text-sm font-medium text-white transition hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-60"
              >
                {isStarting ? "Starting..." : "Start focus session"}
              </button>
            </div>
          </div>
        </div>
      )}

      {isModalOpen && (
        <FormModal
          onSubmit={handleAddNewActivity}
          isSubmitting={isSubmitting}
          onClose={() => setIsModalOpen(false)}
          error={submitError}
        />
      )}
    </main>
  );
}

export default App;
