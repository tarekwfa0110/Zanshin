import type { Activity } from "./Activity";
import SessionControls from "./SessionControls";
import { formatClock } from "./tatami";
import type { PendingClosure } from "./useActiveSession";

const R = 132;
const C = 2 * Math.PI * R;

type SessionViewProps = {
  activity: Activity;
  remainingSeconds: number;
  totalSeconds: number;
  enforcementSupported: boolean;
  enforcementHealthy: boolean;
  enforcementError: string | null;
  pendingClosures: PendingClosure[];
  sessionError: string | null;
  isConfirmingEnd: boolean;
  onRequestEnd: () => void;
  onCancelEnd: () => void;
  onConfirmEnd: () => void;
};

export default function SessionView({
  activity,
  remainingSeconds,
  totalSeconds,
  enforcementSupported,
  enforcementHealthy,
  enforcementError,
  pendingClosures,
  sessionError,
  isConfirmingEnd,
  onRequestEnd,
  onCancelEnd,
  onConfirmEnd,
}: SessionViewProps) {
  const total = Math.max(1, totalSeconds);
  const elapsed = Math.max(0, Math.min(1, (total - remainingSeconds) / total));
  const offset = (C * (1 - elapsed)).toFixed(1);
  const clock = formatClock(remainingSeconds);

  return (
    <main className="session">
      <div className="s-top">
        <i />
        Session in progress
      </div>
      <div className="s-center">
        <span className="lbl">You’re making time for</span>
        <h1>{activity.name}</h1>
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
          onRequestEnd={onRequestEnd}
          onCancelEnd={onCancelEnd}
          onConfirmEnd={onConfirmEnd}
        />
        <div className="s-meta">
          <small>Available apps</small>
          <div className="chips">
            {activity.allowed_apps.length > 0 ? (
              activity.allowed_apps.map((app) => (
                <span key={app} className="chip">
                  {app}
                </span>
              ))
            ) : (
              <span className="chip">None</span>
            )}
          </div>
        </div>
        {enforcementSupported ? (
          enforcementHealthy ? (
            <p className="s-note">
              Apps outside this activity’s allowed list are closed until the session ends; you’ll
              be offered to reopen them afterwards.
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
        {activity.allowed_apps.length === 0 && (
          <p className="s-note warn">
            No apps allowed — every visible app will be closed.
          </p>
        )}
        {pendingClosures
          .map((close) => ({
            ...close,
            secondsLeft: Math.max(
              0,
              Math.ceil(close.expires_at - Math.floor(Date.now() / 1000)),
            ),
          }))
          .filter((close) => close.secondsLeft <= 5)
          .map((close) => (
            <p key={`${close.name}:${close.expires_at}`} role="alert" className="callout warning s-callout">
              {close.name} will close in {close.secondsLeft}s — save your work now.
            </p>
          ))}
        {sessionError && (
          <p role="alert" className="callout alert s-callout">
            {sessionError}
          </p>
        )}
      </div>
    </main>
  );
}
