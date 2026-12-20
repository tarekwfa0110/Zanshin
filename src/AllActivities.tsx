import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import type { Activity } from "./Activity";
import FormModal from "./FormModal";
import SessionControls from "./SessionControls";
import SessionPrepDialog from "./SessionPrepDialog";
import { useActiveSession } from "./useActiveSession";
import { canonicalizeWebsites } from "./websitePolicy";

export default function AllActivities() {
  const [activities, setActivities] = useState<Activity[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [editingActivity, setEditingActivity] = useState<Activity | undefined>();
  const [prepActivity, setPrepActivity] = useState<Activity | null>(null);
  const prepTriggerRef = useRef<HTMLButtonElement | null>(null);
  const editRequestRef = useRef(0);
  const {
    activeSession,
    isConfirmingEnd,
    setIsConfirmingEnd,
    enforcementSupported,
    enforcementHealthy,
    enforcementError,
    remainingTime,
    sessionError,
    isStarting,
    startSession,
    endSession,
  } = useActiveSession();

  const handleStartSession = async (activity: Activity) => {
    setActionError(null);
    if (await startSession(activity)) {
      setPrepActivity(null);
      return;
    }
    // Refresh after a rejection so any changed policy is displayed before retry.
    try {
      const latest = await invoke<Activity[]>("get_activities");
      setActivities(latest);
      setPrepActivity((current) =>
        current && current.id === activity.id
          ? (latest.find((candidate) => candidate.id === activity.id) ?? null)
          : current,
      );
    } catch (error) {
      setActionError(String(error));
    }
  };

  useEffect(() => {
    invoke<Activity[]>("get_activities")
      .then(setActivities)
      .catch((error: unknown) => setLoadError(String(error)))
      .finally(() => setIsLoading(false));
  }, []);

  const updateActivity = async (id: number, activity: Activity) => {
    const updated = await invoke<Activity>("update_activity", { id, activity });
    setActivities((current) =>
      current.map((existing) => (existing.id === id ? updated : existing)),
    );
  };

  const deleteActivity = async (id: number) => {
    setActionError(null);
    try {
      await invoke("delete_activity", { id });
      setActivities((current) => current.filter((activity) => activity.id !== id));
    } catch (error) {
      setActionError(String(error));
    }
  };

  const handleEditActivity = async (data: Omit<Activity, "id">) => {
    if (!editingActivity) return;

    const requestId = ++editRequestRef.current;
    const activity: Activity = { id: editingActivity.id, ...data };
    setIsSubmitting(true);
    setActionError(null);
    try {
      await updateActivity(activity.id, activity);
      if (editRequestRef.current === requestId) {
        setEditingActivity(undefined);
      }
    } catch (error) {
      if (editRequestRef.current === requestId) {
        setActionError(String(error));
      }
    } finally {
      if (editRequestRef.current === requestId) {
        setIsSubmitting(false);
      }
    }
  };

  const closeEditor = () => {
    editRequestRef.current += 1;
    setActionError(null);
    setIsSubmitting(false);
    setEditingActivity(undefined);
  };

  return (
    <main className="mx-auto min-h-screen max-w-6xl px-4 py-10 sm:px-6 lg:px-8">
      <div className="mb-8 flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div>
          <p className="mb-2 text-xs font-semibold uppercase tracking-[0.2em] text-blue-600 dark:text-blue-300">
            Overview
          </p>
          <h1 className="text-left text-3xl font-bold tracking-tight text-slate-900 dark:text-slate-100">
            All Activities
          </h1>
          <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
            {activities.length} {activities.length === 1 ? "activity" : "activities"} registered
          </p>
        </div>

        <Link
          to="/"
          className="inline-flex items-center justify-center rounded-full border border-slate-200 bg-white px-4 py-2 text-sm font-medium text-slate-700 shadow-sm transition hover:border-blue-400 hover:text-blue-600 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100 dark:hover:border-blue-400 dark:hover:text-blue-300"
        >
          Back to home
        </Link>
      </div>

      {loadError && (
        <p role="alert" className="mb-4 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700">
          Couldn't load activities: {loadError}
        </p>
      )}
      {(actionError || sessionError) && !editingActivity && !prepActivity && (
        <div
          role="alert"
          className="mb-4 space-y-1 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700"
        >
          {actionError && <p>{actionError}</p>}
          {sessionError && <p>{sessionError}</p>}
        </div>
      )}

      {activeSession && (
        <section className="mb-6 rounded-2xl border border-blue-200 bg-blue-50 p-5 dark:border-blue-900/60 dark:bg-blue-950/30" aria-live="polite">
          <div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
            <div>
              <p className="text-xs font-semibold uppercase tracking-[0.18em] text-blue-700 dark:text-blue-300">Focus session active</p>
              <h2 className="mt-1 text-xl font-semibold text-slate-900 dark:text-slate-100">{activeSession.activity.name}</h2>
              <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">Time remaining: <span className="font-semibold tabular-nums">{remainingTime}</span></p>
              {enforcementSupported ? (
                enforcementHealthy ? (
                  <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                    Allowed apps are enforced until the session ends.
                  </p>
                ) : enforcementError ? (
                  <p
                    role="alert"
                    className="mt-1 text-xs font-medium text-amber-700 dark:text-amber-300"
                  >
                    App blocking isn&apos;t running: {enforcementError} The timer continues; apps are
                    not being blocked.
                  </p>
                ) : (
                  <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                    Starting app blocking...
                  </p>
                )
              ) : (
                <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                  Timer-only session: app blocking isn&apos;t available on this platform.
                </p>
              )}
            </div>
            <SessionControls
              isConfirmingEnd={isConfirmingEnd}
              onRequestEnd={() => setIsConfirmingEnd(true)}
              onCancelEnd={() => setIsConfirmingEnd(false)}
              onConfirmEnd={() => void endSession()}
            />
          </div>
        </section>
      )}

      {isLoading ? (
        <p className="text-sm text-slate-500">Loading activities...</p>
      ) : activities.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-slate-300 bg-white/80 px-6 py-12 text-center shadow-sm dark:border-slate-700 dark:bg-slate-900/60">
          <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
            No activities yet
          </h2>
          <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
            Add your first activity from the home page to see it here.
          </p>
        </div>
      ) : (
        <section className="grid gap-5 sm:grid-cols-2 xl:grid-cols-3">
          {activities.map((activity) => {
            const websitePolicy = canonicalizeWebsites(activity.allowed_websites);
            return (
            <article
              key={activity.id}
              className="rounded-2xl border border-slate-200 bg-white p-5 shadow-sm transition hover:-translate-y-0.5 hover:shadow-md dark:border-slate-700 dark:bg-slate-900"
            >
              <div className="mb-4 flex items-start justify-between gap-3">
                <div>
                  <h2 className="text-xl font-semibold text-slate-900 dark:text-slate-100">
                    {activity.name}
                  </h2>
                  <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
                    Typical time: {activity.typical_time}
                  </p>
                </div>
                <span className="rounded-full bg-blue-50 px-3 py-1 text-xs font-semibold text-blue-700 dark:bg-blue-500/15 dark:text-blue-300">
                  {activity.duration_minutes} min
                </span>
              </div>

              <div className="space-y-4">
                <div>
                  <h3 className="mb-2 text-sm font-medium text-slate-700 dark:text-slate-200">
                    Allowed Apps
                  </h3>
                  <div className="flex flex-wrap gap-2">
                    {activity.allowed_apps.length > 0 ? (
                      activity.allowed_apps.map((app) => (
                        <span key={app} className="rounded-full bg-slate-100 px-3 py-1 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200">
                          {app}
                        </span>
                      ))
                    ) : (
                      <span className="text-sm text-slate-500 dark:text-slate-400">None</span>
                    )}
                  </div>
                </div>

                <div>
                  <h3 className="mb-2 text-sm font-medium text-slate-700 dark:text-slate-200">
                    Allowed Websites
                  </h3>
                  <div className="flex flex-wrap gap-2">
                    {websitePolicy.websites.length > 0 ? (
                      websitePolicy.websites.map((website) => (
                        <span key={website} className="rounded-full bg-slate-100 px-3 py-1 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200">
                          {website}
                        </span>
                      ))
                    ) : (
                      <span className="text-sm text-slate-500 dark:text-slate-400">None</span>
                    )}
                  </div>

                  <div className="mt-4 flex flex-wrap items-center gap-3">
                    <button
                      type="button"
                      disabled={Boolean(activeSession) || isStarting}
                      onClick={(event) => {
                        prepTriggerRef.current = event.currentTarget;
                        setActionError(null);
                        setPrepActivity(activity);
                      }}
                      className="rounded-full bg-blue-600 px-4 py-2 text-sm font-medium text-white transition hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      {activeSession?.activity.id === activity.id ? "Session active" : "Start session"}
                    </button>
                    {!activeSession && activity.allowed_apps.length === 0 && (
                      <span className="text-xs text-amber-700 dark:text-amber-300">No apps allowed during this session</span>
                    )}
                  </div>
                  <div className="mt-3 flex gap-2">
                    <button
                      type="button"
                      onClick={() => {
                        editRequestRef.current += 1;
                        setActionError(null);
                        setIsSubmitting(false);
                        setEditingActivity(activity);
                      }}
                      className="text-sm font-medium text-slate-500 transition hover:text-blue-600 dark:text-slate-400 dark:hover:text-blue-400"
                    >
                      Edit
                    </button>
                    <span className="text-slate-300 dark:text-slate-600">·</span>
                    <button
                      type="button"
                      onClick={() => void deleteActivity(activity.id)}
                      className="text-sm font-medium text-slate-500 transition hover:text-red-600 dark:text-slate-400 dark:hover:text-red-400"
                    >
                      Delete
                    </button>
                  </div>
                </div>
              </div>
            </article>
            );
          })}
        </section>
      )}

      {prepActivity && (
        <SessionPrepDialog
          activity={prepActivity}
          enforcementSupported={enforcementSupported}
          isStarting={isStarting}
          error={[sessionError, actionError].filter(Boolean).join(" ") || null}
          onClose={() => setPrepActivity(null)}
          onStart={() => void handleStartSession(prepActivity)}
          returnFocusRef={prepTriggerRef}
        />
      )}

      {editingActivity && (
        <FormModal
          isSubmitting={isSubmitting}
          onSubmit={handleEditActivity}
          defaultValues={editingActivity}
          onClose={closeEditor}
          error={actionError}
        />
      )}
    </main>
  );
}
