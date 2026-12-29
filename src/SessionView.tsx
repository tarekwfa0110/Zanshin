import type { Activity } from "./Activity";
import { formatAppName } from "./appName";
import SessionControls from "./SessionControls";
import { formatClock } from "./tatami";

const R = 132;
const C = 2 * Math.PI * R;

type SessionViewProps = {
  activity: Activity;
  remainingSeconds: number;
  totalSeconds: number;
  isPaused: boolean;
  breakRemainingSeconds: number | null;
  enforcementSupported: boolean;
  enforcementHealthy: boolean;
  enforcementError: string | null;
  sessionError: string | null;
  isConfirmingEnd: boolean;
  isUpdatingSession: boolean;
  onRequestEnd: () => void;
  onCancelEnd: () => void;
  onConfirmEnd: () => void;
  onPause: () => void;
  onBreak: () => void;
  onResume: () => void;
  onExtend: (minutes: number) => void;
};

export default function SessionView({
  activity,
  remainingSeconds,
  totalSeconds,
  isPaused,
  breakRemainingSeconds,
  enforcementSupported,
  enforcementHealthy,
  enforcementError,
  sessionError,
  isConfirmingEnd,
  isUpdatingSession,
  onRequestEnd,
  onCancelEnd,
  onConfirmEnd,
  onPause,
  onBreak,
  onResume,
  onExtend,
}: SessionViewProps) {
  const total = Math.max(1, totalSeconds);
  const elapsed = Math.max(0, Math.min(1, (total - remainingSeconds) / total));
  const offset = (C * (1 - elapsed)).toFixed(1);
  const clock = formatClock(remainingSeconds);
  const breakClock =
    breakRemainingSeconds !== null ? formatClock(breakRemainingSeconds) : null;

  return (
    <main className="session">
      <div className="s-top">
        <i />
        {isPaused ? "Session paused" : "Session in progress"}
      </div>
      <div className="s-center">
        <span className="lbl">You’re making time for</span>
        <h1>{activity.name}</h1>
        {isPaused && (
          <div className="paused-banner" role="status">
            {breakClock
              ? `Break — resumes in ${breakClock}`
              : "Paused — enforcement suspended"}
          </div>
        )}
        <div className="ringwrap">
          <svg viewBox="0 0 300 300" aria-hidden="true">
            <circle className="ring-bg" cx="150" cy="150" r={R} />
            <circle
              className="ring-fg"
              cx="150"
              cy="150"
              r={R}
              strokeDasharray={C.toFixed(1)}
              strokeDashoffset={offset}
            />
            <circle className="anchor" cx="150" cy={150 - R} r="2.6" />
          </svg>
          <div className="timer" role="timer" aria-label={`${clock} remaining`}>
            {clock}
          </div>
        </div>
        <SessionControls
          isConfirmingEnd={isConfirmingEnd}
          isPaused={isPaused}
          isBusy={isUpdatingSession}
          onRequestEnd={onRequestEnd}
          onCancelEnd={onCancelEnd}
          onConfirmEnd={onConfirmEnd}
          onPause={onPause}
          onBreak={onBreak}
          onResume={onResume}
          onExtend={onExtend}
        />
        <div className="s-meta">
          <small>Available apps</small>
          <div className="chips">
            {activity.allowed_apps.length > 0 ? (
              activity.allowed_apps.map((app) => (
                <span key={app} className="chip">
                  {formatAppName(app)}
                </span>
              ))
            ) : (
              <span className="chip">None</span>
            )}
          </div>
        </div>
        {isPaused ? (
          <p className="s-note">
            The timer is frozen and app blocking is paused. Resume when you’re ready to continue
            with the same remaining time.
          </p>
        ) : enforcementSupported ? (
          enforcementHealthy ? (
            <p className="s-note">
              Apps outside this activity’s allowed list are closed until the session ends; you’ll
              be offered to reopen them afterwards.
              {activity.allowed_websites.length > 0 &&
                " Validly signed Chrome and Edge stay open because this activity allows websites."}
            </p>
          ) : enforcementError ? (
            <p role="alert" className="callout alert s-callout">
              App blocking isn’t running: {enforcementError} The timer continues; apps are not being
              blocked.
            </p>
          ) : (
            <p className="s-note">Starting app blocking...</p>
          )
        ) : (
          <p className="s-note">
            Timer-only session: app blocking isn’t available on this platform.
          </p>
        )}
        {!isPaused && activity.allowed_apps.length === 0 && (
          <p className="s-note warn">
            {activity.allowed_websites.length > 0
              ? "No apps allowed - every visible app except validly signed Chrome and Edge will be closed."
              : "No apps allowed - every visible app will be closed."}
          </p>
        )}
        {sessionError && (
          <p role="alert" className="callout alert s-callout">
            {sessionError}
          </p>
        )}
      </div>
    </main>
  );
}
