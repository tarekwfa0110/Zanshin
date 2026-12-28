import { useEffect, useMemo, useRef, useState } from "react";
import type { RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Activity, AppCandidate, WebsiteCandidate } from "./Activity";
import CandidatePicker from "./CandidatePicker";
import type { PickerCandidate } from "./CandidatePicker";
import Dialog from "./Dialog";

const APP_SOURCE_ORDER = ["running", "installed", "shortcut", "other"];
const APP_SOURCE_LABELS: Record<string, string> = {
  running: "Running apps",
  installed: "Installed apps",
  shortcut: "Start Menu shortcuts",
  other: "Other",
};

const WEBSITE_SOURCE_ORDER = ["tab", "activity", "bookmark", "other"];
const WEBSITE_SOURCE_LABELS: Record<string, string> = {
  tab: "Open tabs in your browser",
  activity: "Used in your activities",
  bookmark: "Browser bookmarks",
  other: "Other",
};

function FormModal({
  onSubmit,
  isSubmitting,
  defaultValues,
  onClose,
  error,
  returnFocusRef,
}: {
  onSubmit: (data: Omit<Activity, "id">) => Promise<void>;
  isSubmitting: boolean;
  defaultValues?: Activity;
  onClose: () => void;
  error?: string | null;
  returnFocusRef?: RefObject<HTMLElement | null>;
}) {
  const isEditing = Boolean(defaultValues);
  const [allowedApps, setAllowedApps] = useState<string[]>(
    () => defaultValues?.allowed_apps ?? [],
  );
  const [allowedWebsites, setAllowedWebsites] = useState<string[]>(
    () => defaultValues?.allowed_websites ?? [],
  );

  const [appCandidates, setAppCandidates] = useState<AppCandidate[]>([]);
  const [appLoading, setAppLoading] = useState(true);
  const [appError, setAppError] = useState<string | null>(null);
  const appRequest = useRef(0);

  const [websiteCandidates, setWebsiteCandidates] = useState<WebsiteCandidate[]>([]);
  const [websiteLoading, setWebsiteLoading] = useState(true);
  const [websiteError, setWebsiteError] = useState<string | null>(null);
  const [includeBookmarks, setIncludeBookmarks] = useState(false);
  const websiteRequest = useRef(0);

  const loadApps = () => {
    const requestId = ++appRequest.current;
    setAppLoading(true);
    setAppError(null);
    invoke<AppCandidate[]>("get_app_candidates")
      .then((result) => {
        if (appRequest.current === requestId) setAppCandidates(result);
      })
      .catch((loadError: unknown) => {
        if (appRequest.current === requestId) setAppError(String(loadError));
      })
      .finally(() => {
        if (appRequest.current === requestId) setAppLoading(false);
      });
  };

  const loadWebsites = (bookmarks: boolean) => {
    const requestId = ++websiteRequest.current;
    setWebsiteLoading(true);
    setWebsiteError(null);
    invoke<WebsiteCandidate[]>("get_website_candidates", {
      includeBookmarks: bookmarks,
    })
      .then((result) => {
        if (websiteRequest.current === requestId) setWebsiteCandidates(result);
      })
      .catch((loadError: unknown) => {
        if (websiteRequest.current === requestId) setWebsiteError(String(loadError));
      })
      .finally(() => {
        if (websiteRequest.current === requestId) setWebsiteLoading(false);
      });
  };

  useEffect(() => {
    loadApps();
    loadWebsites(false);
    return () => {
      appRequest.current += 1;
      websiteRequest.current += 1;
    };
    // Initial load only; retries and the bookmark opt-in call the loaders
    // directly so bookmarks are never read without an explicit opt-in.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const appPickerCandidates = useMemo<PickerCandidate[]>(
    () =>
      appCandidates.map((candidate) => ({
        value: candidate.exe,
        label: candidate.name,
        detail: candidate.exe,
        source: candidate.source,
        icon: candidate.icon,
      })),
    [appCandidates],
  );

  const websitePickerCandidates = useMemo<PickerCandidate[]>(
    () =>
      websiteCandidates.map((candidate) => ({
        value: candidate.domain,
        label: candidate.domain,
        detail: candidate.title,
        source: candidate.source,
        icon: candidate.icon,
        active: candidate.active,
      })),
    [websiteCandidates],
  );

  const handleBookmarksChange = (checked: boolean) => {
    setIncludeBookmarks(checked);
    loadWebsites(checked);
  };

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const formData = new FormData(event.currentTarget);

    const data: Omit<Activity, "id"> = {
      name: String(formData.get("name") ?? ""),
      typical_time: String(formData.get("typical_time") ?? ""),
      duration_minutes: Number(formData.get("duration_minutes") ?? 0),
      allowed_apps: allowedApps,
      allowed_websites: allowedWebsites,
    };

    await onSubmit(data);
  };

  return (
    <Dialog
      ariaLabel={isEditing ? "Edit activity" : "New activity"}
      className="editor"
      onClose={onClose}
      canClose={!isSubmitting}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">{isEditing ? "Edit activity" : "New activity"}</span>
        <button
          type="button"
          className="x"
          onClick={onClose}
          disabled={isSubmitting}
          aria-label="Close"
        >
          ×
        </button>
      </div>
      <h2>{isEditing ? "Edit activity" : "New activity"}</h2>
      {error && (
        <p role="alert" className="callout alert panel-alert">
          {error}
        </p>
      )}
      <form onSubmit={handleSubmit}>
        <label className="field" htmlFor="name">
          <span>Name</span>
          <input
            autoFocus
            data-autofocus
            required
            type="text"
            name="name"
            id="name"
            defaultValue={defaultValues?.name}
            placeholder="Activity name"
          />
        </label>
        <div className="pair">
          <label className="field" htmlFor="typical_time">
            <span>Usual time</span>
            <input
              required
              type="time"
              name="typical_time"
              id="typical_time"
              defaultValue={defaultValues?.typical_time ?? "09:00"}
            />
          </label>
          <label className="field" htmlFor="duration_minutes">
            <span>Duration — minutes</span>
            <input
              required
              min={1}
              type="number"
              name="duration_minutes"
              id="duration_minutes"
              defaultValue={defaultValues?.duration_minutes ?? 60}
              placeholder="60"
            />
          </label>
        </div>

        <CandidatePicker
          id="allowed_apps_picker"
          label="Allowed applications"
          selected={allowedApps}
          onChange={setAllowedApps}
          candidates={appPickerCandidates}
          loading={appLoading}
          error={appError}
          onRetry={loadApps}
          sourceOrder={APP_SOURCE_ORDER}
          sourceLabels={APP_SOURCE_LABELS}
          placeholder="Search apps or type an executable, e.g. zed.exe"
          freeTextLabel="Add app"
          iconKind="app"
          disabled={isSubmitting}
          footer={
            <p className="field-hint">
              Pick apps or type an executable name and press Enter. Commas paste multiple
              entries.
            </p>
          }
        />

        <CandidatePicker
          id="allowed_websites_picker"
          label="Allowed websites"
          selected={allowedWebsites}
          onChange={setAllowedWebsites}
          candidates={websitePickerCandidates}
          loading={websiteLoading}
          error={websiteError}
          onRetry={() => loadWebsites(includeBookmarks)}
          sourceOrder={WEBSITE_SOURCE_ORDER}
          sourceLabels={WEBSITE_SOURCE_LABELS}
          placeholder="Search open tabs or type a domain, e.g. github.com"
          freeTextLabel="Add site"
          iconKind="website"
          emptyNote="Open tabs from your configured browser will appear here once the browser guard is connected. You can still type a domain above."
          disabled={isSubmitting}
          footer={
            <>
              <label className="checkbox-row" htmlFor="include-bookmarks">
                <input
                  type="checkbox"
                  id="include-bookmarks"
                  checked={includeBookmarks}
                  onChange={(event) => handleBookmarksChange(event.target.checked)}
                  disabled={isSubmitting}
                />
                Include bookmarks from Chrome, Edge and Firefox
              </label>
              <p className="field-hint">
                Open tabs and their icons come from the browser guard (incognito tabs are
                skipped). Enter domains separated by commas; subdomains are included
                automatically. Bookmarks are read locally and only domains/titles are shown;
                nothing leaves this device.
              </p>
            </>
          }
        />

        <div className="actions">
          <button
            type="button"
            className="textlink"
            disabled={isSubmitting}
            onClick={() => onClose()}
          >
            Cancel
          </button>
          <button type="submit" className="btn" disabled={isSubmitting}>
            {isSubmitting ? "Saving..." : "Save activity"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
export default FormModal;
