import { openUrl } from "@tauri-apps/plugin-opener";
import type { RefObject } from "react";
import type { Activity } from "./Activity";
import { formatAppName } from "./appName";
import { CandidateIcon } from "./CandidatePicker";
import Dialog from "./Dialog";
import { categoryFor } from "./tatami";
import { canonicalizeWebsites } from "./websitePolicy";
import type { CandidateIconMaps } from "./useCandidateIcons";

type ActivityDetailDialogProps = {
  activity: Activity;
  isSessionActive: boolean;
  error: string | null;
  onClose: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onStart: () => void;
  returnFocusRef?: RefObject<HTMLElement | null>;
  iconMaps?: CandidateIconMaps;
};

export default function ActivityDetailDialog({
  activity,
  isSessionActive,
  error,
  onClose,
  onEdit,
  onDelete,
  onStart,
  returnFocusRef,
  iconMaps,
}: ActivityDetailDialogProps) {
  const category = categoryFor(activity.name);
  const websitePolicy = canonicalizeWebsites(activity.allowed_websites);

  return (
    <Dialog
      ariaLabel={`${activity.name} details`}
      onClose={onClose}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">Activity details</span>
        <button type="button" className="x" onClick={onClose} aria-label="Close">
          ×
        </button>
      </div>
      <span className="cat">
        <i />
        {category}
      </span>
      <h2>{activity.name}</h2>
      <div className="stats">
        <div>
          <small>Usual time</small>
          <b>{activity.typical_time}</b>
        </div>
        <div>
          <small>Duration</small>
          <b>{activity.duration_minutes} min</b>
        </div>
      </div>
      <div className="block">
        <small>Allowed apps</small>
        <div className="chips">
          {activity.allowed_apps.length > 0 ? (
            activity.allowed_apps.map((app) => (
              <span key={app} className="chip chip-with-icon">
                <CandidateIcon
                  icon={iconMaps?.apps.get(app.toLowerCase())}
                  label={formatAppName(app)}
                  kind="app"
                />
                {formatAppName(app)}
              </span>
            ))
          ) : (
            <span className="chip">None</span>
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
                className="chip chip-button chip-with-icon"
                title={`Open ${website} in your browser`}
                onClick={() => {
                  void openUrl(`https://${website}`).catch(() => {});
                }}
              >
                <CandidateIcon
                  icon={iconMaps?.websites.get(website.toLowerCase())}
                  label={website}
                  kind="website"
                />
                {website} ↗
              </button>
            ))
          ) : (
            <span className="chip">None</span>
          )}
        </div>
      </div>
      {error && (
        <p role="alert" className="callout alert panel-alert">
          {error}
        </p>
      )}
      <div className="actions">
        <button type="button" className="textlink danger actions-start" onClick={onDelete}>
          Delete
        </button>
        <button type="button" className="textlink" onClick={onEdit}>
          Edit activity
        </button>
        <button type="button" className="btn" disabled={isSessionActive} onClick={onStart}>
          {isSessionActive ? "Session in progress" : "Start focusing"}
        </button>
      </div>
    </Dialog>
  );
}
