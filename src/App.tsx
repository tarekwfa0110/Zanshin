import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Link, useLocation } from "react-router-dom";
import "./App.css";
import type { Activity } from "./Activity";
import ActivityDetailDialog from "./ActivityDetailDialog";
import FormModal from "./FormModal";
import PendingClosureWarnings from "./PendingClosureWarnings";
import SessionPrepDialog from "./SessionPrepDialog";
import SessionView from "./SessionView";
import TopBar from "./TopBar";
import { ArrowIcon, PencilIcon, SearchIcon } from "./icons";
import {
  accessPreview,
  categoryFor,
  formatClock,
  kanjiForCategory,
  pad2,
} from "./tatami";
import { useActiveSession } from "./useActiveSession";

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
  const location = useLocation();
  const isLibrary = location.pathname === "/all-activities";

  const [activities, setActivities] = useState<Activity[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [chosenActivity, setChosenActivity] = useState<Activity | null>(null);
  const [editorState, setEditorState] = useState<{ activity: Activity | null } | null>(null);
  const [prepActivity, setPrepActivity] = useState<Activity | null>(null);
  const [query, setQuery] = useState("");
  const dialogReturnFocusRef = useRef<HTMLElement | null>(null);
  const editRequestRef = useRef(0);

  const {
    activeSession,
    isConfirmingEnd,
    setIsConfirmingEnd,
    enforcementSupported,
    enforcementHealthy,
    enforcementError,
    remainingSeconds,
    sessionError,
    isStarting,
    closedApps,
    pendingClosures,
    reopenClosedApps,
    dismissClosedApps,
    startSession,
    endSession,
  } = useActiveSession();

  useEffect(() => {
    invoke<Activity[]>("get_activities")
      .then(setActivities)
      .catch((error: unknown) => setLoadError(String(error)))
      .finally(() => setIsLoading(false));
  }, []);

  // Dialogs belong to the page they were opened from.
  useEffect(() => {
    editRequestRef.current += 1;
    setChosenActivity(null);
    setEditorState(null);
    setPrepActivity(null);
    setFormError(null);
    setActionError(null);
    setIsSubmitting(false);
    window.scrollTo(0, 0);
  }, [location.pathname]);

  const featuredActivities = useMemo(
    () =>
      [...activities]
        .sort((first, second) => scoreActivity(second) - scoreActivity(first))
        .slice(0, 3),
    [activities],
  );

  const filteredActivities = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return activities;
    return activities.filter((activity) => activity.name.toLowerCase().includes(q));
  }, [activities, query]);

  const totalSeconds = activeSession
    ? Math.max(1, activeSession.ends_at - activeSession.started_at)
    : 1;

  const openDetail = (activity: Activity, trigger: HTMLElement | null) => {
    dialogReturnFocusRef.current = trigger;
    setActionError(null);
    setChosenActivity(activity);
  };

  const openEditor = (activity: Activity | null, trigger?: HTMLElement | null) => {
    if (trigger) dialogReturnFocusRef.current = trigger;
    editRequestRef.current += 1;
    setFormError(null);
    setActionError(null);
    setIsSubmitting(false);
    setChosenActivity(null);
    setEditorState({ activity });
  };

  const closeEditor = () => {
    editRequestRef.current += 1;
    setFormError(null);
    setIsSubmitting(false);
    setEditorState(null);
  };

  const requestStart = (activity: Activity) => {
    setActionError(null);
    setChosenActivity(null);
    setPrepActivity(activity);
  };

  const handleSaveActivity = async (data: Omit<Activity, "id">) => {
    if (!editorState) return;
    const editingActivity = editorState.activity;
    const requestId = ++editRequestRef.current;
    setIsSubmitting(true);
    setFormError(null);
    try {
      if (editingActivity) {
        const updated = await invoke<Activity>("update_activity", {
          id: editingActivity.id,
          activity: { id: editingActivity.id, ...data },
        });
        if (editRequestRef.current !== requestId) return;
        setActivities((current) =>
          current.map((existing) => (existing.id === editingActivity.id ? updated : existing)),
        );
      } else {
        const created = await invoke<Activity>("add_activity", { activity: data });
        if (editRequestRef.current !== requestId) return;
        setActivities((current) => [...current, created]);
      }
      setEditorState(null);
    } catch (error) {
      if (editRequestRef.current === requestId) {
        setFormError(String(error));
      }
    } finally {
      if (editRequestRef.current === requestId) {
        setIsSubmitting(false);
      }
    }
  };

  const handleDeleteActivity = async (activity: Activity) => {
    setActionError(null);
    try {
      await invoke("delete_activity", { id: activity.id });
      setActivities((current) => current.filter((item) => item.id !== activity.id));
      setChosenActivity((current) => (current && current.id === activity.id ? null : current));
      setPrepActivity((current) => (current && current.id === activity.id ? null : current));
    } catch (error) {
      setActionError(String(error));
    }
  };

  const handleStartSession = async (activity: Activity) => {
    setActionError(null);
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
      setActionError(String(error));
    }
  };

  const showGlobalActionError = Boolean(actionError) && !prepActivity && !chosenActivity;
  const showGlobalSessionError =
    Boolean(sessionError) && !prepActivity && !(activeSession && !isLibrary);
  const hasPageAlerts = Boolean(loadError) || showGlobalActionError || showGlobalSessionError;

  return (
    <>
      <TopBar
        page={isLibrary ? "activities" : "today"}
        sessionActive={Boolean(activeSession)}
      />

      {hasPageAlerts && (
        <div className="page-alerts">
          {loadError && (
            <p role="alert" className="callout alert">
              Couldn't load activities: {loadError}
            </p>
          )}
          {showGlobalActionError && (
            <p role="alert" className="callout alert">
              {actionError}
            </p>
          )}
          {showGlobalSessionError && (
            <p role="alert" className="callout alert">
              {sessionError}
            </p>
          )}
        </div>
      )}

      {!activeSession && closedApps.length > 0 && (
        <div className="page-alerts">
          <div className="callout reopen-banner" role="status">
            <div>
              <b>Zanshin closed {closedApps.length} {closedApps.length === 1 ? "app" : "apps"} during your session</b>
              <span>
                {closedApps.map((app) => app.title || app.name).join(", ")}
              </span>
            </div>
            <div className="reopen-actions">
              <button type="button" className="btn" onClick={() => void reopenClosedApps()}>
                Reopen
              </button>
              <button type="button" className="textlink" onClick={() => void dismissClosedApps()}>
                Dismiss
              </button>
            </div>
          </div>
        </div>
      )}

      {activeSession && pendingClosures.length > 0 && (
        <div className="page-alerts">
          <PendingClosureWarnings pendingClosures={pendingClosures} />
        </div>
      )}

      {!isLibrary ? (
        activeSession ? (
          <SessionView
            activity={activeSession.activity}
            remainingSeconds={remainingSeconds}
            totalSeconds={totalSeconds}
            enforcementSupported={enforcementSupported}
            enforcementHealthy={enforcementHealthy}
            enforcementError={enforcementError}
            sessionError={sessionError}
            isConfirmingEnd={isConfirmingEnd}
            onRequestEnd={() => setIsConfirmingEnd(true)}
            onCancelEnd={() => setIsConfirmingEnd(false)}
            onConfirmEnd={() => void endSession()}
          />
        ) : (
          <main className="home">
            <div className="intro">
              <i />
              <p>Choose where you want to put your focus.</p>
            </div>

            {isLoading ? (
              <p className="loading">Loading activities...</p>
            ) : activities.length === 0 ? (
              <div className="empty-home">
                <span className="jp" aria-hidden="true">
                  心
                </span>
                <h2>No activities yet</h2>
                <p>Create your first activity to start focusing.</p>
                <button
                  type="button"
                  className="btn"
                  onClick={(event) => openEditor(null, event.currentTarget)}
                >
                  ＋ New activity
                </button>
              </div>
            ) : (
              <div className="scrolls">
                {featuredActivities.map((activity, index) => {
                  const category = categoryFor(activity.name);
                  return (
                    <button
                      key={activity.id}
                      type="button"
                      className="scroll"
                      onClick={(event) => openDetail(activity, event.currentTarget)}
                    >
                      <span className="kanji" aria-hidden="true">
                        {kanjiForCategory(category)}
                      </span>
                      <div className="sc-top">
                        <span className="cat">{category}</span>
                        <span className="no">{pad2(index + 1)}</span>
                      </div>
                      <h2>{activity.name}</h2>
                      <p className="note">{accessPreview(activity)}</p>
                      <div className="sc-foot">
                        <span className="time">{activity.typical_time}</span>
                        <span className="dot" />
                        <span className="dur">{activity.duration_minutes} min</span>
                        <span className="arrow">
                          <ArrowIcon />
                        </span>
                      </div>
                    </button>
                  );
                })}
                {activities.length < 3 && (
                  <button
                    type="button"
                    className="addcard"
                    onClick={(event) => openEditor(null, event.currentTarget)}
                  >
                    <span aria-hidden="true">＋</span>
                    <strong>Add an activity</strong>
                  </button>
                )}
              </div>
            )}
          </main>
        )
      ) : (
        <main className="library">
          <div className="lib-head">
            <h1>Activities</h1>
            <button
              type="button"
              className="btn"
              onClick={(event) => openEditor(null, event.currentTarget)}
            >
              ＋ New activity
            </button>
          </div>

          {activeSession && (
            <div className="session-strip">
              <span className="s-top">
                <i />
                Session in progress
              </span>
              <span className="strip-name">{activeSession.activity.name}</span>
              <span className="strip-time">{formatClock(remainingSeconds)}</span>
              <Link to="/" className="textlink">
                View session
              </Link>
            </div>
          )}

          <div className="searchwrap">
            <SearchIcon />
            <input
              id="search"
              className="search"
              type="text"
              placeholder="Search activities"
              aria-label="Search activities"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
          </div>

          {isLoading ? (
            <p className="loading">Loading activities...</p>
          ) : (
            <div className="grid">
              {filteredActivities.length === 0 ? (
                <p className="empty">
                  {activities.length === 0
                    ? "No activities yet. Add your first activity to begin."
                    : `Nothing here matches “${query.trim()}”.`}
                </p>
              ) : (
                filteredActivities.map((activity) => {
                  const category = categoryFor(activity.name);
                  const position = activities.findIndex((item) => item.id === activity.id);
                  return (
                    <article key={activity.id} className="sheetcard">
                      <div className="scard-top">
                        <span className="cat">
                          <i />
                          {category}
                        </span>
                        <span className="no">{pad2(position + 1)}</span>
                      </div>
                      <h2>
                        <button
                          type="button"
                          className="sheetcard-open"
                          onClick={(event) => openDetail(activity, event.currentTarget)}
                        >
                          {activity.name}
                        </button>
                      </h2>
                      <div className="scard-foot">
                        <span className="t">{activity.typical_time}</span>
                        <span>{activity.duration_minutes} min</span>
                        <button
                          type="button"
                          className="pen"
                          title="Edit activity"
                          aria-label={`Edit ${activity.name}`}
                          onClick={(event) => openEditor(activity, event.currentTarget)}
                        >
                          <PencilIcon />
                        </button>
                      </div>
                    </article>
                  );
                })
              )}
              <button
                type="button"
                className="addcard"
                onClick={(event) => openEditor(null, event.currentTarget)}
              >
                <span aria-hidden="true">＋</span>
                <strong>Add an activity</strong>
              </button>
            </div>
          )}
        </main>
      )}

      {chosenActivity && (
        <ActivityDetailDialog
          activity={chosenActivity}
          isSessionActive={Boolean(activeSession)}
          error={actionError}
          onClose={() => {
            setActionError(null);
            setChosenActivity(null);
          }}
          onEdit={() => openEditor(chosenActivity)}
          onDelete={() => void handleDeleteActivity(chosenActivity)}
          onStart={() => requestStart(chosenActivity)}
          returnFocusRef={dialogReturnFocusRef}
        />
      )}

      {prepActivity && (
        <SessionPrepDialog
          activity={prepActivity}
          enforcementSupported={enforcementSupported}
          isStarting={isStarting}
          error={[sessionError, actionError].filter(Boolean).join(" ") || null}
          onClose={() => {
            setActionError(null);
            setPrepActivity(null);
          }}
          onStart={() => void handleStartSession(prepActivity)}
          returnFocusRef={dialogReturnFocusRef}
        />
      )}

      {editorState && (
        <FormModal
          key={editorState.activity?.id ?? "new"}
          isSubmitting={isSubmitting}
          onSubmit={handleSaveActivity}
          defaultValues={editorState.activity ?? undefined}
          onClose={closeEditor}
          error={formError}
          returnFocusRef={dialogReturnFocusRef}
        />
      )}
    </>
  );
}

export default App;
