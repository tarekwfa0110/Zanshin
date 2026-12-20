import { useEffect, useMemo, useRef } from "react";
import type { RefObject } from "react";
import type { Activity } from "./Activity";
import { canonicalizeWebsites } from "./websitePolicy";

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function getFocusableElements(container: HTMLElement) {
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
}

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
  const dialogRef = useRef<HTMLDivElement>(null);
  const websitePolicy = useMemo(
    () => canonicalizeWebsites(activity.allowed_websites),
    [activity.allowed_websites],
  );

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    dialog.focus();
    const trigger = returnFocusRef?.current;
    return () => {
      if (trigger?.isConnected) trigger.focus();
    };
  }, [returnFocusRef]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 px-4 py-6 backdrop-blur-sm"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !isStarting) {
          onClose();
          return;
        }
        if (event.key !== "Tab") return;
        const dialog = dialogRef.current;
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
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label={`Start ${activity.name} focus session`}
        tabIndex={-1}
        className="max-h-[calc(100vh-3rem)] w-full max-w-lg overflow-y-auto rounded-3xl border border-slate-200 bg-white p-6 shadow-2xl outline-none dark:border-slate-700 dark:bg-slate-900"
      >
        <p className="text-xs font-semibold uppercase tracking-[0.2em] text-blue-600 dark:text-blue-300">
          Focus session
        </p>
        <h2 className="mt-2 text-2xl font-semibold text-slate-900 dark:text-slate-100">
          {activity.name}
        </h2>
        <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
          {activity.duration_minutes} minutes · usual time {activity.typical_time}
        </p>

        <div className="mt-5">
          <h3 className="text-sm font-medium text-slate-700 dark:text-slate-200">
            Allowed apps
          </h3>
          <div className="mt-2 flex flex-wrap gap-2">
            {activity.allowed_apps.length > 0 ? (
              activity.allowed_apps.map((app) => (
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

        {activity.allowed_apps.length === 0 && enforcementSupported && (
          <p className="mt-4 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200">
            No apps are allowed — every visible app will be closed when the session starts.
          </p>
        )}

        <div className="mt-5">
          <h3 className="text-sm font-medium text-slate-700 dark:text-slate-200">
            Allowed websites
          </h3>
          <div className="mt-2 flex flex-wrap gap-2">
            {websitePolicy.websites.length > 0 ? (
              websitePolicy.websites.map((website) => (
                <span
                  key={website}
                  className="rounded-full bg-slate-100 px-3 py-1 text-xs font-medium text-slate-700 dark:bg-slate-800 dark:text-slate-200"
                >
                  {website}
                </span>
              ))
            ) : (
              <span className="text-sm text-slate-500 dark:text-slate-400">None</span>
            )}
          </div>
          <p className="mt-3 text-xs text-slate-500 dark:text-slate-400">
            Website blocking requires the Zanshin Focus Guard extension to be installed and connected in Chrome or Edge. Allowed domains include their subdomains.
          </p>
        </div>
        {websitePolicy.websites.length === 0 && (
          <p className="mt-3 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200">
            No websites are allowed — all regular websites will be blocked when Focus Guard is connected.
          </p>
        )}
        {websitePolicy.omitted > 0 && (
          <p className="mt-3 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200">
            {websitePolicy.omitted} saved website {websitePolicy.omitted === 1 ? "entry is" : "entries are"} unsupported or beyond the 4,000-site limit and will not be enforced.
          </p>
        )}

        {error && (
          <p
            role="alert"
            className="mt-4 rounded-xl border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-700 dark:border-red-900/60 dark:bg-red-950/40 dark:text-red-200"
          >
            {error}
          </p>
        )}

        <div className="mt-6 flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
          <button
            type="button"
            disabled={isStarting}
            onClick={onClose}
            className="inline-flex items-center justify-center rounded-full border border-slate-300 px-4 py-2.5 text-sm font-medium text-slate-700 transition hover:border-slate-400 hover:text-slate-900 disabled:cursor-not-allowed disabled:opacity-60 dark:border-slate-700 dark:text-slate-200 dark:hover:border-slate-600 dark:hover:text-white"
          >
            Choose another
          </button>
          <button
            type="button"
            disabled={isStarting}
            onClick={onStart}
            className="inline-flex items-center justify-center rounded-full bg-blue-600 px-4 py-2.5 text-sm font-medium text-white transition hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-60"
          >
            {isStarting ? "Starting..." : "Start focus session"}
          </button>
        </div>
      </div>
    </div>
  );
}
