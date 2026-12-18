import { useEffect, useRef } from "react";

type SessionControlsProps = {
  isConfirmingEnd: boolean;
  onRequestEnd: () => void;
  onCancelEnd: () => void;
  onConfirmEnd: () => void;
};

export default function SessionControls({
  isConfirmingEnd,
  onRequestEnd,
  onCancelEnd,
  onConfirmEnd,
}: SessionControlsProps) {
  const cancelButtonRef = useRef<HTMLButtonElement>(null);
  const endEarlyButtonRef = useRef<HTMLButtonElement>(null);
  const restoreEndEarlyFocusRef = useRef(false);

  useEffect(() => {
    if (isConfirmingEnd) {
      restoreEndEarlyFocusRef.current = false;
      cancelButtonRef.current?.focus();
    } else if (restoreEndEarlyFocusRef.current) {
      restoreEndEarlyFocusRef.current = false;
      endEarlyButtonRef.current?.focus();
    }
  }, [isConfirmingEnd]);

  return (
    <div className="flex flex-col items-end gap-2">
      {isConfirmingEnd && (
        <div
          role="alertdialog"
          aria-label="Confirm ending focus session"
          className="flex flex-wrap items-center justify-end gap-2 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-700 dark:bg-amber-950/40 dark:text-amber-200"
        >
          <span>End this focus session early?</span>
          <button
            type="button"
            onClick={onConfirmEnd}
            className="rounded-full bg-amber-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-amber-500"
          >
            Confirm end
          </button>
          <button
            ref={cancelButtonRef}
            type="button"
            onClick={() => {
              restoreEndEarlyFocusRef.current = true;
              onCancelEnd();
            }}
            className="rounded-full border border-amber-400 px-3 py-1.5 text-xs font-medium transition hover:bg-amber-100 dark:hover:bg-amber-900/40"
          >
            Keep focusing
          </button>
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        {!isConfirmingEnd && (
          <button
            ref={endEarlyButtonRef}
            type="button"
            onClick={onRequestEnd}
            className="rounded-full border border-slate-300 px-4 py-2 text-sm font-medium text-slate-700 transition hover:bg-white dark:border-slate-600 dark:text-slate-200 dark:hover:bg-slate-900"
          >
            End early
          </button>
        )}
        <button
          type="button"
          onClick={onConfirmEnd}
          className="rounded-full bg-red-600 px-4 py-2 text-sm font-medium text-white transition hover:bg-red-500"
        >
          Emergency exit
        </button>
      </div>
    </div>
  );
}
