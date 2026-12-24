import { openUrl } from "@tauri-apps/plugin-opener";
import type { RefObject } from "react";
import type { Activity } from "./Activity";
import Dialog from "./Dialog";
import { categoryFor, describeActivity } from "./tatami";

type SessionPrepDialogProps = {
  activity: Activity;
  enforcementSupported: boolean;
  isStarting: boolean;
  error: string | null;
  onClose: () => void;
  onStart: () => void;
  returnFocusRef?: RefObject<HTMLElement | null>;
};

export default function SessionPrepDialog({
  activity,
  enforcementSupported,
  isStarting,
  error,
  onClose,
  onStart,
  returnFocusRef,
}: SessionPrepDialogProps) {
  const category = categoryFor(activity.name);

  return (
    <Dialog
      ariaLabel={`Start ${activity.name} focus session`}
      className="prep"
      onClose={onClose}
      canClose={!isStarting}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">Focus session</span>
        <button
          type="button"
          className="x"
          onClick={onClose}
          disabled={isStarting}
          aria-label="Close"
        >
          ×
        </button>
      </div>
      <span className="cat">
        <i />
        {category}
      </span>
      <h2>{activity.name}</h2>
      <p>{describeActivity(activity)}</p>
      <div className="stats">
        <div>
          <small>Duration</small>
          <b>{activity.duration_minutes} min</b>
        </div>
        <div>
          <small>Usual time</small>
          <b>{activity.typical_time}</b>
        </div>
      </div>

      <div className="block">
        <small>Allowed apps</small>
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
        <p className="note">
          {enforcementSupported
            ? activity.allowed_websites.length > 0
              ? "Apps outside this list will be closed while the session runs and offered for reopening afterwards; validly signed Chrome and Edge stay open because this activity allows websites. Save your work before starting."
              : "Apps outside this list will be closed while the session runs and offered for reopening afterwards. Save your work before starting."
            : "This session will only run a timer; app blocking isn't available on this platform."}
        </p>
      </div>

      {activity.allowed_apps.length === 0 && enforcementSupported && (
        <p className="callout warning panel-alert">
          {activity.allowed_websites.length > 0
            ? "No apps are allowed - every visible app except validly signed Google Chrome and Microsoft Edge will be closed when the session starts."
            : "No apps are allowed - every visible app will be closed when the session starts."}
        </p>
      )}

      <div className="block">
        <small>Allowed websites</small>
        <div className="chips">
          {activity.allowed_websites.length > 0 ? (
            activity.allowed_websites.map((website) => (
              <button
                key={website}
                type="button"
                className="chip chip-button"
                title={`Open ${website} in your browser`}
                onClick={() => {
                  void openUrl(`https://${website}`).catch(() => {});
                }}
              >
                {website} ↗
              </button>
            ))
          ) : (
            <span className="chip">None</span>
          )}
        </div>
        <p className="note">
          Website blocking requires the Zanshin Focus Guard extension to be installed and connected
          in Chrome or Edge. Allowed domains include their subdomains.
          {activity.allowed_websites.length > 0 &&
            enforcementSupported &&
            " Official, validly signed Chrome and Edge stay open during the session because this activity allows websites; destinations are restricted only when Focus Guard is installed and connected in the profile you use."}
        </p>
      </div>

      {activity.allowed_websites.length === 0 && (
        <p className="callout warning panel-alert">
          No websites are allowed — all regular websites will be blocked when Focus Guard is
          connected.
        </p>
      )}

      {error && (
        <p role="alert" className="callout alert panel-alert">
          {error}
        </p>
      )}

      <div className="actions">
        <button type="button" className="textlink" disabled={isStarting} onClick={onClose}>
          Choose another
        </button>
        <button type="button" className="btn" disabled={isStarting} onClick={onStart}>
          {isStarting ? "Starting..." : "Start focusing"}
        </button>
      </div>
    </Dialog>
  );
}
