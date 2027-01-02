import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Link, useLocation, useNavigate } from "react-router-dom";
import "./App.css";
import "./Phase4.css";
import type { Activity, SessionHistoryEntry } from "./Activity";
import ActivityDetailDialog from "./ActivityDetailDialog";
import { formatAppName } from "./appName";
import { CandidateIcon } from "./CandidatePicker";
import { useCandidateIcons } from "./useCandidateIcons";
import { applyTheme, isThemeMode } from "./theme";
import FormModal from "./FormModal";
import OnboardingDialog from "./OnboardingDialog";
import PendingClosureWarnings from "./PendingClosureWarnings";
import SessionPrepDialog from "./SessionPrepDialog";
import SessionView from "./SessionView";
import SettingsPage from "./SettingsPage";
import StatsPage from "./StatsPage";
import TopBar, { type TopBarPage } from "./TopBar";
import type { Settings } from "./Settings";
import { ArrowIcon, PencilIcon, SearchIcon } from "./icons";
import {
  categoryFor,
  formatClock,
  kanjiForCategory,
  pad2,
} from "./tatami";
import { recommendActivities } from "./recommender";
import { useActiveSession } from "./useActiveSession";
import { useZoom } from "./useZoom";

function pageForPath(pathname: string): TopBarPage {
  if (pathname === "/all-activities") return "activities";
  if (pathname === "/stats") return "stats";
  if (pathname === "/settings") return "settings";
  return "today";
}

function App() {
  const location = useLocation();
  const navigate = useNavigate();
  const page = pageForPath(location.pathname);
  const isLibrary = page === "activities";

  const [activities, setActivities] = useState<Activity[]>([]);
  const [history, setHistory] = useState<SessionHistoryEntry[]>([]);
  const [justFinishedActivityId, setJustFinishedActivityId] = useState<number | null>(null);
  const [isLoading, setIsLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [chosenActivity, setChosenActivity] = useState<Activity | null>(null);
  const [editorState, setEditorState] = useState<{ activity: Activity | null } | null>(null);
  const [prepActivity, setPrepActivity] = useState<Activity | null>(null);
  const [showOnboarding, setShowOnboarding] = useState(false);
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
  } = useActiveSession();
  const { zoomLevel, applyZoom } = useZoom();
  const iconMaps = useCandidateIcons();

  useEffect(() => {
    invoke<Activity[]>("get_activities")
      .then(setActivities)
      .catch((error: unknown) => setLoadError(String(error)))
      .finally(() => setIsLoading(false));
  }, []);

  useEffect(() => {
    invoke<SessionHistoryEntry[]>("get_session_history")
      .then(setHistory)
      .catch(() => setHistory([]));
  }, []);

  // Show the browser-guard onboarding wizard once on first launch.
  useEffect(() => {
    invoke<Settings>("get_settings")
      .then((loaded) => {
        if (isThemeMode(loaded.theme)) applyTheme(loaded.theme);
        if (!loaded.onboarding_completed) setShowOnboarding(true);
      })
      .catch(() => {});
  }, []);

  const finishOnboarding = async () => {
    setShowOnboarding(false);
    try {
      const current = await invoke<Settings>("get_settings");
      if (!current.onboarding_completed) {
        await invoke<Settings>("update_settings", {
          settings: { ...current, onboarding_completed: true },
        });
      }
    } catch {
      // Onboarding completion is best-effort; it is offered again next launch.
    }
  };

  // Keyboard shortcuts: Alt+1..4 switch pages, Alt+P pauses/resumes a session.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey) return;
      // Navigating mid-save would cancel the editor and drop its result.
      if (isSubmitting) return;
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }
      switch (event.key) {
        case "1":
          event.preventDefault();
          navigate("/");
          break;
        case "2":
          event.preventDefault();
          navigate("/all-activities");
          break;
        case "3":
          event.preventDefault();
          navigate("/stats");
          break;
        case "4":
          event.preventDefault();
          navigate("/settings");
          break;
        default:
          if (event.key.toLowerCase() === "p" && activeSession) {
            event.preventDefault();
            if (activeSession.paused_at !== null) {
              void resumeSession();
            } else {
              void pauseSession();
            }
          }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [navigate, activeSession, pauseSession, resumeSession, isSubmitting]);

  // Refresh history and remember the activity that just finished so the
  // recommender does not immediately suggest it again.
  const previousSessionActivityIdRef = useRef<number | null>(null);
  useEffect(() => {
    const currentId = activeSession?.activity.id ?? null;
    const previousId = previousSessionActivityIdRef.current;
    if (previousId !== null && currentId === null) {
      setJustFinishedActivityId(previousId);
      invoke<SessionHistoryEntry[]>("get_session_history")
        .then(setHistory)
        .catch(() => {});
    }
    previousSessionActivityIdRef.current = currentId;
  }, [activeSession]);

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
      recommendActivities(activities, history, { justFinishedActivityId }).slice(0, 3),
    [activities, history, justFinishedActivityId],
  );

  const filteredActivities = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return activities;
    return activities.filter((activity) => activity.name.toLowerCase().includes(q));
  }, [activities, query]);

  const totalSeconds = activeSession
    ? Math.max(1, remainingSeconds, activeSession.activity.duration_minutes * 60)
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
    // One click from the detail dialog starts the session directly;
    // SessionPrepDialog is only the retry surface after a failed start.
    setActionError(null);
    setChosenActivity(null);
    void handleStartSession(activity);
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
    Boolean(sessionError) && !prepActivity && !(activeSession && page === "today");
  const hasPageAlerts = Boolean(loadError) || showGlobalActionError || showGlobalSessionError;

  return (
    <>
      <TopBar page={page} sessionActive={Boolean(activeSession)} />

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
        <div className="reopen-bar" role="status">
          <div className="reopen-text">
            <b>
              {closedApps.length} {closedApps.length === 1 ? "app" : "apps"} closed — reopen them?
            </b>
            <span>
              {closedApps
                .map((app) => app.title || formatAppName(app.name))
                .join(", ")}
            </span>
          </div>
          <div className="reopen-actions">
            <button type="button" className="btn btn-lg" onClick={() => void reopenClosedApps()}>
              Reopen apps
            </button>
            <button type="button" className="textlink" onClick={() => void dismissClosedApps()}>
              Dismiss
            </button>
          </div>
        </div>
      )}

      {activeSession && pendingClosures.length > 0 && (
        <div className="page-alerts">
          <PendingClosureWarnings pendingClosures={pendingClosures} />
        </div>
      )}

      {page === "settings" ? (
        <SettingsPage
          onOpenOnboarding={() => setShowOnboarding(true)}
          zoomLevel={zoomLevel}
          onZoomChange={applyZoom}
        />
      ) : page === "stats" ? (
        <StatsPage />
      ) : !isLibrary ? (
        activeSession ? (
          <SessionView
            activity={activeSession.activity}
            remainingSeconds={remainingSeconds}
            totalSeconds={totalSeconds}
            isPaused={activeSession.paused_at !== null}
            breakRemainingSeconds={breakRemainingSeconds}
            enforcementSupported={enforcementSupported}
            enforcementHealthy={enforcementHealthy}
            enforcementError={enforcementError}
            sessionError={sessionError}
            isConfirmingEnd={isConfirmingEnd}
            isUpdatingSession={isUpdatingSession}
            onRequestEnd={() => setIsConfirmingEnd(true)}
            onCancelEnd={() => setIsConfirmingEnd(false)}
            onConfirmEnd={() => void endSession()}
            onPause={() => void pauseSession()}
            onBreak={() => void pauseSession(5)}
            onResume={() => void resumeSession()}
            onExtend={(minutes) => void extendSession(minutes)}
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
                {featuredActivities.map(({ activity, reason }, index) => {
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
                      <span className="reason">{reason}</span>
                      <span className="today-icons">
                        {activity.allowed_apps.length === 0 &&
                        activity.allowed_websites.length === 0 ? (
                          <span className="note">No apps allowed — everything else closes.</span>
                        ) : (
                          <>
                            {activity.allowed_apps.slice(0, 6).map((app) => (
                              <span
                                key={app}
                                className="today-icon"
                                title={formatAppName(app)}
                                role="img"
                                aria-label={formatAppName(app)}
                              >
                                <CandidateIcon
                                  icon={iconMaps.apps.get(app.toLowerCase())}
                                  label={formatAppName(app)}
                                  kind="app"
                                />
                              </span>
                            ))}
                            {activity.allowed_apps.length > 6 && (
                              <span className="today-icon-more">+{activity.allowed_apps.length - 6}</span>
                            )}
                            {activity.allowed_websites.slice(0, 6).map((website) => (
                              <span
                                key={website}
                                className="today-icon"
                                title={website}
                                role="img"
                                aria-label={website}
                              >
                                <CandidateIcon
                                  icon={iconMaps.websites.get(website.toLowerCase())}
                                  label={website}
                                  kind="website"
                                />
                              </span>
                            ))}
                            {activity.allowed_websites.length > 6 && (
                              <span className="today-icon-more">
                                +{activity.allowed_websites.length - 6}
                              </span>
                            )}
                          </>
                        )}
                      </span>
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
          iconMaps={iconMaps}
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

      {showOnboarding && (
        <OnboardingDialog
          onClose={() => void finishOnboarding()}
          returnFocusRef={dialogReturnFocusRef}
        />
      )}
    </>
  );
}

export default App;
