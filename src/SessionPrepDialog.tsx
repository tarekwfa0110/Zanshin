import { openUrl } from "@tauri-apps/plugin-opener";
import type { RefObject } from "react";
import type { Activity } from "./Activity";
import { formatAppName } from "./appName";
import Dialog from "./Dialog";
import { categoryFor } from "./tatami";
import { canonicalizeWebsites } from "./websitePolicy";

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
  const retry = Boolean(error);
  const websitePolicy = canonicalizeWebsites(activity.allowed_websites);

  return (
    <Dialog
      ariaLabel={`Start ${activity.name} focus session`}
      className="prep"
      onClose={onClose}
      canClose={!isStarting}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">Couldn't start session</span>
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
      <h2>{retry ? "Try again" : activity.name}</h2>
      {retry && error && <p>{error}</p>}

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
                {formatAppName(app)}
              </span>
            ))
          ) : (
            <span className="chip">None — all others will close</span>
          )}
        </div>
      </div>

      <div className="block">
        <small>Allowed websites</small>
        <div className="chips">
          {websitePolicy.websites.length > 0 ? (
            websitePolicy.websites.map((website) => (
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
            <span className="chip">None — all sites blocked</span>
          )}
        </div>
      </div>

      {websitePolicy.omitted > 0 && (
        <p className="s-note warn">
          {websitePolicy.omitted} saved website{" "}
          {websitePolicy.omitted === 1 ? "entry is" : "entries are"} unsupported or beyond the
          4,000-site limit and will not be enforced.
        </p>
      )}

      <p className="note">
        {enforcementSupported
          ? "Other apps will close (and can be reopened after). Save your work first."
          : "App blocking isn't available here — this runs as a timer only."}
      </p>

      <div className="actions">
        <button type="button" className="textlink" disabled={isStarting} onClick={onClose}>
          Cancel
        </button>
        <button type="button" className="btn" disabled={isStarting} onClick={onStart}>
          {isStarting ? "Starting…" : "Start session"}
        </button>
      </div>
    </Dialog>
  );
}
